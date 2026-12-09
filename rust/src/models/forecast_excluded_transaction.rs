//! The `forecast_excluded_transactions` table: `App\Models\ForecastExcludedTransaction`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::ForecastExclusionReason;
use crate::models::{Transaction, php_date};

/// A row of `forecast_excluded_transactions`: a transaction left out of the estimated spend.
#[model]
pub struct ForecastExcludedTransaction {
    pub id: Uuid,
    pub transaction_id: Uuid,
    pub reason: ForecastExclusionReason,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,

    /// The transaction, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub transaction: BelongsTo<Transaction>,
}

/// `Database\Factories\ForecastExcludedTransactionFactory`.
#[factory(ForecastExcludedTransaction)]
pub struct ForecastExcludedTransactionFactory;

impl ForecastExcludedTransactionFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<ForecastExcludedTransaction> {
        create!(ForecastExcludedTransaction {
            transaction: Transaction::factory(),
            reason: ForecastExclusionReason::OneOff,
        })
    }
}
