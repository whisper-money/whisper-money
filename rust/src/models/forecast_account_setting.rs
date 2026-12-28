//! The `forecast_account_settings` table: `App\Models\ForecastAccountSetting`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::concerns::{self, SoftDeletes};
use crate::models::{Account, model_date};

/// A row of `forecast_account_settings`: how the forecast treats one account (included or not, the
/// balance it should stay above, the yearly interest it earns in basis points).
#[model]
pub struct ForecastAccountSetting {
    pub id: Uuid,
    pub account_id: Uuid,
    #[default]
    pub included: bool,
    pub minimum_balance: Option<i64>,
    pub annual_rate_bps: Option<i32>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    /// The account, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub account: BelongsTo<Account>,
}

// @parity policy:App\Policies\ForecastAccountSettingPolicy
concerns::handles_forecast_ownership!(ForecastAccountSettingPolicy for ForecastAccountSetting, owner: |row| Account::query().filter(Account::id.eq(row.account_id) & Account::not_deleted()).value(Account::user_id).await?);

/// `Database\Factories\ForecastAccountSettingFactory`.
#[factory(ForecastAccountSetting)]
pub struct ForecastAccountSettingFactory;

impl ForecastAccountSettingFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<ForecastAccountSetting> {
        create!(ForecastAccountSetting {
            account: Account::factory(),
            included: true,
            minimum_balance: None,
            annual_rate_bps: None,
        })
    }
}
