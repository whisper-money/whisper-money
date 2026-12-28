use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::models::model_date;

/// A row of `exchange_rates`: one day's rates from a base currency, keyed by lowercase currency
/// code (`{"eur": 0.92, …}`). The rates stay a JSON value, so they serialize back exactly as read.
#[model]
pub struct ExchangeRate {
    pub id: u64,
    pub base_currency: String,
    #[serde(serialize_with = "model_date::serialize_day")]
    pub date: Date,
    pub rates: serde_json::Value,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
}

/// `Database\Factories\ExchangeRateFactory`.
#[factory(ExchangeRate)]
pub struct ExchangeRateFactory;

impl ExchangeRateFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ExchangeRate> {
        let rates = json!({
            "eur": fake.float(0.8..=1.2),
            "gbp": fake.float(0.7..=0.9),
            "jpy": fake.float(100.0..=160.0),
        });

        create!(ExchangeRate {
            base_currency: "usd",
            date: fake.past_date(50.years()),
            rates,
        })
    }
}
