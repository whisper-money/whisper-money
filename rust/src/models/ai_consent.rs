use laravel::db::Condition;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::concerns::SoftDeletes;
use crate::models::{User, php_date};

/// A row of `ai_consents`: a user's consent to send their data to the AI features, for one scope
/// and one version of the consent text, until revoked.
#[model]
pub struct AiConsent {
    pub id: Uuid,
    pub user_id: Uuid,
    #[default]
    pub scope: String,
    pub version: String,
    #[serde(serialize_with = "php_date::serialize_required")]
    pub accepted_at: Timestamp,
    #[serde(serialize_with = "php_date::serialize")]
    pub revoked_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
}

impl AiConsent {
    pub const SCOPE_FINANCE: &str = "finance";

    /// The PHP default of `ai_suggestions.consent_version`.
    pub const DEFAULT_VERSION: &str = "1";

    /// Unrevoked consents to `version` of `scope`'s text: `scopeActive`. PHP reads the version from
    /// `ai_suggestions.consent_version`.
    // TODO(D5): read `ai_suggestions.consent_version` from the config (`AI_SUGGESTIONS_CONSENT_VERSION`).
    #[must_use]
    pub fn active(scope: &str, version: &str) -> Condition {
        Self::scope.eq(scope) & Self::version.eq(version) & Self::revoked_at.is_null()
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
            version: AiConsent::DEFAULT_VERSION,
            accepted_at: laravel::now().timestamp(),
        })
    }

    #[must_use]
    pub fn revoked(self) -> Self {
        self.state(|consent, _| consent.revoked_at(laravel::now().timestamp()))
    }
}
