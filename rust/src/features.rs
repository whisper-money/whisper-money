//! The Pennant features of `app/Features`, stored in the PHP app's `features` table the way
//! Pennant's database driver stores them, so either backend reads what the other wrote.
//!
//! Pennant names a class-based feature by its class and a user scope by the model's class and
//! key (`App\Models\User|<uuid>`); the guest (null) scope is `__laravel_null` in both. Values are
//! JSON (`true`, `false`, `"trial_yearly"`), and the first check of a scope stores what the
//! feature resolved, as Pennant does.

use std::collections::HashMap;

use laravel::db::{self, col, values};
use laravel::feature::{self, FeatureStore, HasFeatures, ScopeKey, StoredValues, flag};
use serde::{Deserialize, Serialize};

use crate::models::User;

/// The prefix the framework files a user's values under (`User|<id>`).
const FRAMEWORK_USER_SCOPE: &str = "User|";

/// The prefix Pennant files a user's values under: the model's class, as no morph map is set.
/// Users are the only scope the app's features take, so no other kind is translated.
const PENNANT_USER_SCOPE: &str = "App\\Models\\User|";

/// Gates the cash-flow forecast and what ships with it. Off until activated per user; guests read
/// it as off without a lookup.
// @parity feature:App\Features\Forecast
#[flag(name = "App\\Features\\Forecast")]
pub fn forecast(_user: &User) -> bool {
    false
}

/// Gates the dashboard notice that teaches how to connect an AI assistant to the AI Connector (the
/// MCP server). Off for everyone until activated per user.
// @parity feature:App\Features\AiConnectorNotice
#[flag(name = "App\\Features\\AiConnectorNotice")]
pub fn ai_connector_notice(_user: &User) -> bool {
    false
}

/// The arms of the onboarding gate's copy experiment (`OnboardingGateCopy::ARMS`).
pub const GATE_COPY_ARMS: [&str; 2] = ["trial_yearly", "trial_monthly"];

/// Keeps this experiment's split independent of any other one hashed off the same user ids.
const GATE_COPY_SALT: &str = "onboarding-gate-copy-two-arms:";

/// What `OnboardingGateCopy` stores: `true` (the global switch, or `feature:enable … all` written
/// over an arm), or an arm. `false` is the inactive `None`. Any other stored value (a string that
/// isn't an arm, like the dropped `control`, or another JSON type) still reads back, as out of the
/// experiment: failing to read it would make the framework resolve it again and overwrite the row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GateCopy {
    On(bool),
    Arm(String),
    Other(serde_json::Value),
}

/// A/B test on the copy of the onboarding bank and broker gate. The guest scope is the
/// experiment's global switch: running until `feature:disable … all` stores `false` against it.
/// A user is drawn into an arm by a salted hash of their id.
// @parity feature:App\Features\OnboardingGateCopy
#[flag(name = "App\\Features\\OnboardingGateCopy")]
pub async fn onboarding_gate_copy(user: Option<&User>) -> laravel::Result<Option<GateCopy>> {
    let Some(user) = user else {
        return Ok(Some(GateCopy::On(true)));
    };

    // The guest check never reaches this branch again, so the recursion ends there.
    let running = Box::pin(feature::guest::<User>().active(crate::features::onboarding_gate_copy)).await?;

    Ok(running.then(|| GateCopy::Arm(hashed_arm(user).to_owned())))
}

/// The arm a user's gate is drawn in, or `None` when the experiment is off for them:
/// `OnboardingGateCopy::armFor`.
///
/// # Errors
///
/// Fails when the stored value can't be read or written.
pub async fn gate_copy_arm_for(user: &User) -> laravel::Result<Option<&'static str>> {
    Ok(match user.features().value(onboarding_gate_copy).await? {
        Some(GateCopy::On(true)) => Some(hashed_arm(user)),
        Some(GateCopy::Arm(arm)) => GATE_COPY_ARMS.into_iter().find(|known| *known == arm),
        Some(GateCopy::On(false) | GateCopy::Other(_)) | None => None,
    })
}

/// PHP's `crc32()` of the salted id, modulo the arms.
fn hashed_arm(user: &User) -> &'static str {
    let hash = crc32fast::hash(format!("{GATE_COPY_SALT}{}", user.id).as_bytes());

    GATE_COPY_ARMS[hash as usize % GATE_COPY_ARMS.len()]
}

/// The `features` table as Pennant's database driver keeps it. It replaces the framework's
/// `database` store, which files users under `User|<id>`, with Pennant's scope names.
pub struct PennantStore {
    pub connection: Option<String>,
    pub table: String,
}

impl PennantStore {
    fn rows(&self) -> db::Builder {
        db::table(self.table.as_str()).when_some(self.connection.clone(), db::Builder::connection)
    }

    /// The scope as Pennant serializes it: `App\Models\User|<uuid>` for a user.
    fn scope(scope: &ScopeKey) -> String {
        scope
            .as_str()
            .strip_prefix(FRAMEWORK_USER_SCOPE)
            .map_or_else(|| scope.as_str().to_owned(), |id| format!("{PENNANT_USER_SCOPE}{id}"))
    }
}

impl FeatureStore for PennantStore {
    async fn get_many(&self, features: &[&str], scopes: &[ScopeKey]) -> laravel::Result<StoredValues> {
        let keys: HashMap<String, &ScopeKey> = scopes.iter().map(|scope| (Self::scope(scope), scope)).collect();
        let stored: Vec<&str> = keys.keys().map(String::as_str).collect();
        let rows: Vec<(String, String, String)> = self
            .rows()
            .filter(col("name").is_in(features) & col("scope").is_in(stored))
            .select(["name", "scope", "value"])
            .get()
            .await?;

        Ok(rows
            .into_iter()
            .filter_map(|(name, scope, value)| Some(((name, (*keys.get(&scope)?).clone()), value)))
            .collect())
    }

    async fn add(&self, feature: &str, scope: &ScopeKey, value: &str) -> laravel::Result<Option<String>> {
        let scope = Self::scope(scope);
        let now = laravel::now().timestamp();
        let row = values! { name: feature, scope: scope.as_str(), value: value, created_at: now, updated_at: now };
        if self.rows().insert_or_ignore(row).await? > 0 {
            return Ok(None);
        }

        // Another check stored it first: its value wins, as Pennant's retry after a unique-key clash.
        self.rows()
            .filter(col("name").eq(feature) & col("scope").eq(scope.as_str()))
            .shared_lock()
            .value("value")
            .await
    }

    async fn set(&self, feature: &str, scope: &ScopeKey, value: &str) -> laravel::Result<()> {
        let now = laravel::now().timestamp();
        let row = values! { name: feature, scope: Self::scope(scope), value: value, created_at: now, updated_at: now };
        self.rows()
            .upsert([row], ["name", "scope"], ["value", "updated_at"])
            .await?;

        Ok(())
    }

    async fn update_all(&self, feature: &str, value: &str) -> laravel::Result<()> {
        self.rows()
            .filter(col("name").eq(feature))
            .update(values! { value: value, updated_at: laravel::now().timestamp() })
            .await?;

        Ok(())
    }

    async fn forget(&self, feature: &str, scope: &ScopeKey) -> laravel::Result<()> {
        self.rows()
            .filter(col("name").eq(feature) & col("scope").eq(Self::scope(scope)))
            .delete()
            .await?;

        Ok(())
    }

    async fn purge(&self, features: &[&str]) -> laravel::Result<()> {
        self.rows().filter(col("name").is_in(features)).delete().await?;

        Ok(())
    }

    async fn stored_names(&self) -> laravel::Result<Vec<String>> {
        self.rows().distinct().pluck("name").await
    }
}
