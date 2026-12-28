//! The `forecast_excluded_transactions` table: `App\Models\ForecastExcludedTransaction`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::ForecastExclusionReason;
use crate::models::concerns::{self, SoftDeletes};
use crate::models::{Transaction, model_date};

/// A row of `forecast_excluded_transactions`: a transaction left out of the estimated spend.
#[model]
pub struct ForecastExcludedTransaction {
    pub id: Uuid,
    pub transaction_id: Uuid,
    pub reason: ForecastExclusionReason,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    /// The transaction, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub transaction: BelongsTo<Transaction>,
}

// @parity policy:App\Policies\ForecastExcludedTransactionPolicy
concerns::handles_forecast_ownership!(ForecastExcludedTransactionPolicy for ForecastExcludedTransaction, owner: |row| Transaction::query().filter(Transaction::id.eq(row.transaction_id) & Transaction::not_deleted()).value(Transaction::user_id).await?);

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
