//! The `forecast_matches` table: `App\Models\ForecastMatch`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::enums::ForecastMatchedBy;
use crate::models::concerns::{self, SoftDeletes};
use crate::models::{ForecastItem, Transaction, model_date};

/// A row of `forecast_matches`: the transaction that fulfilled one occurrence of a forecast line,
/// and how far its amount was from the expected one.
#[model]
pub struct ForecastMatch {
    pub id: Uuid,
    pub forecast_item_id: Uuid,
    pub occurrence_date: Date,
    pub transaction_id: Uuid,
    pub matched_by: ForecastMatchedBy,
    #[default]
    pub deviation: i64,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    /// The line, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub forecast_item: BelongsTo<ForecastItem>,
    /// The transaction, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub transaction: BelongsTo<Transaction>,
}

// @parity policy:App\Policies\ForecastMatchPolicy
concerns::handles_forecast_ownership!(ForecastMatchPolicy for ForecastMatch, owner: |row| ForecastItem::query().filter(ForecastItem::id.eq(row.forecast_item_id) & ForecastItem::not_deleted()).value(ForecastItem::user_id).await?);

/// `Database\Factories\ForecastMatchFactory`: an automatic match in the last month. PHP books the
/// transaction on the line's owner and account; here pass them with `.recycle(&user)` and
/// `.recycle(&account)`.
#[factory(ForecastMatch)]
pub struct ForecastMatchFactory;

impl ForecastMatchFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ForecastMatch> {
        let today = laravel::now().date();

        create!(ForecastMatch {
            forecast_item: ForecastItem::factory(),
            occurrence_date: fake.date_between(today.saturating_sub(1.month()), today),
            transaction: Transaction::factory(),
            matched_by: ForecastMatchedBy::Auto,
            deviation: 0,
        })
    }
}
