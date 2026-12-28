use laravel::db::{self, Condition};
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::config::ai::AiSuggestions;
use crate::models::concerns::SoftDeletes;
use crate::models::{User, model_date};

/// A row of `ai_consents`: a user's consent to send their data to the AI features, for one scope
/// and one version of the consent text, until revoked.
#[model]
pub struct AiConsent {
    pub id: Uuid,
    pub user_id: Uuid,
    #[default]
    pub scope: String,
    pub version: String,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub accepted_at: Timestamp,
    #[serde(serialize_with = "model_date::serialize")]
    pub revoked_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
}

impl AiConsent {
    pub const SCOPE_FINANCE: &str = "finance";

    /// Unrevoked consents to the current version of `scope`'s text (`ai_suggestions.consent_version`):
    /// `scopeActive`.
    ///
    /// # Errors
    ///
    /// Fails when a PHP test's override of the version doesn't deserialize.
    pub async fn active(scope: &str) -> laravel::Result<Condition> {
        let version = AiSuggestions::consent_version().await?;

        Ok(Self::scope.eq(scope) & Self::version.eq(version) & Self::revoked_at.is_null())
    }

    /// Consents accepted on `day`, in the app's timezone (UTC): `whereDate('accepted_at', $day)`.
    #[must_use]
    pub fn accepted_on(day: Date) -> Condition {
        db::raw!("date(ai_consents.accepted_at) = {day}").into()
    }
}

/// `Database\Factories\AiConsentFactory`: a consent to the current finance text, accepted now.
#[factory(AiConsent)]
pub struct AiConsentFactory;

impl AiConsentFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<AiConsent> {
        create!(AiConsent {
            user: User::factory(),
            scope: AiConsent::SCOPE_FINANCE,
            version: laravel::config().section::<AiSuggestions>().consent_version.clone(),
            accepted_at: laravel::now().timestamp(),
        })
    }

    #[must_use]
    pub fn revoked(self) -> Self {
        self.state(|consent, _| consent.revoked_at(laravel::now().timestamp()))
    }
}
