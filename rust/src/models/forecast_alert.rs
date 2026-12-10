//! The `forecast_alerts` table: `App\Models\ForecastAlert`.
//!
//! Left to the forecast alerts task (TODO): `detailsFrom`, which reads the evaluator's
//! `ForecastAlertFinding`.

use laravel::model::{BelongsTo, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::ToSpan;
use laravel::time::civil::Date;

use crate::enums::ForecastAlertLevel;
use crate::models::concerns::{self, BelongsToSpace};
use crate::models::{Account, User, php_date, php_json};

/// A row of `forecast_alerts`: a month in which an account's projected balance dips too low, and
/// whether the user was told and the dip has gone away since. Serializes without `space_id`.
#[model(hooks)]
pub struct ForecastAlert {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub account_id: Uuid,
    pub month: Date,
    pub level: ForecastAlertLevel,
    #[serde(serialize_with = "php_date::serialize_required")]
    pub first_seen_at: Timestamp,
    #[serde(serialize_with = "php_date::serialize")]
    pub notified_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub resolved_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,
    pub lowest_balance: Option<i64>,
    pub lowest_on: Option<Date>,
    #[serde(serialize_with = "php_json::serialize_option")]
    pub causes: Option<serde_json::Value>,
    pub snoozed_until: Option<Date>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    /// The account, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub account: BelongsTo<Account>,
}

impl Hooks for ForecastAlert {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for ForecastAlert {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl ForecastAlert {
    /// The key that pairs a stored alert with the evaluator's finding for the same account and
    /// month (`ForecastAlertFinding::keyFor`): `<account id>|<Y-m>`.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}|{}", self.account_id, self.month.strftime("%Y-%m"))
    }
}

// @parity policy:App\Policies\ForecastAlertPolicy
concerns::handles_forecast_ownership!(ForecastAlertPolicy for ForecastAlert, owner: |row| Some(row.user_id));

/// `Database\Factories\ForecastAlertFactory`: a strong alert about next month. Pass the owner with
/// `.recycle(&user)` so the account is theirs too.
#[factory(ForecastAlert)]
pub struct ForecastAlertFactory;

impl ForecastAlertFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<ForecastAlert> {
        let now = laravel::now();

        create!(ForecastAlert {
            user: User::factory(),
            account: Account::factory(),
            month: now.date().first_of_month().saturating_add(1.month()),
            level: ForecastAlertLevel::Strong,
            first_seen_at: now.timestamp(),
        })
    }

    #[must_use]
    pub fn soft(self) -> Self {
        self.state(|alert, _| alert.level(ForecastAlertLevel::Soft))
    }
}
