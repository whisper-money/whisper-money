//! The `budget_transactions` table: `App\Models\BudgetTransaction`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{BudgetPeriod, Transaction, model_date};

/// A row of `budget_transactions`: what one transaction counts towards one budget period, stored
/// positive for an expense.
#[model]
pub struct BudgetTransaction {
    pub id: Uuid,
    pub transaction_id: Uuid,
    pub budget_period_id: Uuid,
    pub amount: i64,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    /// The transaction, deleted or not, as a required relation always has its row.
    #[belongs_to]
    pub transaction: BelongsTo<Transaction>,
    #[belongs_to]
    pub budget_period: BelongsTo<BudgetPeriod>,
}

/// `Database\Factories\BudgetTransactionFactory`.
#[factory(BudgetTransaction)]
pub struct BudgetTransactionFactory;

impl BudgetTransactionFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<BudgetTransaction> {
        create!(BudgetTransaction {
            transaction: Transaction::factory(),
            budget_period: BudgetPeriod::factory(),
            amount: fake.number(1000..=50_000_i64),
        })
    }
}
