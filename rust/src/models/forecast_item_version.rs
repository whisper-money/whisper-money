//! The `forecast_item_versions` table: `App\Models\ForecastItemVersion`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::models::{ForecastItem, php_date};

/// A row of `forecast_item_versions`: a forecast line's amount from `effective_from` on.
#[model]
pub struct ForecastItemVersion {
    pub id: Uuid,
    pub forecast_item_id: Uuid,
    pub effective_from: Date,
    pub amount: i64,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,

    /// The line, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub forecast_item: BelongsTo<ForecastItem>,
}

/// `Database\Factories\ForecastItemVersionFactory`.
#[factory(ForecastItemVersion)]
pub struct ForecastItemVersionFactory;

impl ForecastItemVersionFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ForecastItemVersion> {
        let today = laravel::now().date();

        create!(ForecastItemVersion {
            forecast_item: ForecastItem::factory(),
            effective_from: fake.date_between(today.saturating_sub(6.months()), today),
            amount: -fake.number(1000..=100_000_i64),
        })
    }
}
