//! The `forecast_item_overrides` table: `App\Models\ForecastItemOverride`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::models::concerns::{self, SoftDeletes};
use crate::models::{ForecastItem, model_date};

/// A row of `forecast_item_overrides`: one occurrence of a forecast line changed by the user (a
/// different amount, moved to another day, or skipped).
#[model]
pub struct ForecastItemOverride {
    pub id: Uuid,
    pub forecast_item_id: Uuid,
    pub occurrence_date: Date,
    pub amount: Option<i64>,
    pub moved_to: Option<Date>,
    #[default]
    pub skipped: bool,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    /// The line, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub forecast_item: BelongsTo<ForecastItem>,
}

// @parity policy:App\Policies\ForecastItemOverridePolicy
concerns::handles_forecast_ownership!(ForecastItemOverridePolicy for ForecastItemOverride, owner: |row| ForecastItem::query().filter(ForecastItem::id.eq(row.forecast_item_id) & ForecastItem::not_deleted()).value(ForecastItem::user_id).await?);

/// `Database\Factories\ForecastItemOverrideFactory`: a different amount on an occurrence in the
/// next six months.
#[factory(ForecastItemOverride)]
pub struct ForecastItemOverrideFactory;

impl ForecastItemOverrideFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ForecastItemOverride> {
        let today = laravel::now().date();

        create!(ForecastItemOverride {
            forecast_item: ForecastItem::factory(),
            occurrence_date: fake.date_between(today, today.saturating_add(6.months())),
            amount: Some(-fake.number(1000..=100_000_i64)),
        })
    }

    #[must_use]
    pub fn skipped(self) -> Self {
        self.state(|row, _| row.amount(None::<i64>).skipped(true))
    }
}
