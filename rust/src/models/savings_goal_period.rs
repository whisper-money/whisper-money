//! The `savings_goal_periods` table: `App\Models\SavingsGoalPeriod`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;

use crate::enums::MonthlyTargetType;
use crate::models::{SavingsGoal, decimal_number, model_date};

/// A row of `savings_goal_periods`: one calendar month of a monthly savings goal.
///
/// It freezes the target in force that month, never what was saved: that is always summed live
/// from the goal's tagged transactions, so a transaction that syncs late lands in its month.
#[model]
pub struct SavingsGoalPeriod {
    pub id: Uuid,
    pub savings_goal_id: Uuid,
    pub month: Date,
    pub target_type: MonthlyTargetType,
    pub target_amount: Option<i64>,
    #[serde(serialize_with = "decimal_number::serialize_option")]
    pub target_rate: Option<Decimal>,
    /// `None` while a share-of-income target has no complete month of income behind it yet, and
    /// is followed live until the month closes.
    pub resolved_target_amount: Option<i64>,
    /// The income a share-of-income target was worked out from; `None` for a fixed amount, and
    /// while the target is followed live.
    pub income_base: Option<i64>,
    #[serde(serialize_with = "model_date::serialize")]
    pub closed_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub closed_notified_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub reminder_notified_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub savings_goal: BelongsTo<SavingsGoal>,
}

impl SavingsGoalPeriod {
    /// The month as `Y-m`, the key a goal's history is indexed by.
    #[must_use]
    pub fn month_key(&self) -> String {
        self.month.strftime("%Y-%m").to_string()
    }
}

/// `Database\Factories\SavingsGoalPeriodFactory`: this month of a monthly goal, at a fixed target.
#[factory(SavingsGoalPeriod)]
pub struct SavingsGoalPeriodFactory;

impl SavingsGoalPeriodFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<SavingsGoalPeriod> {
        create!(SavingsGoalPeriod {
            savings_goal: SavingsGoal::factory().monthly(30_000),
            month: laravel::now().date().first_of_month(),
            target_type: MonthlyTargetType::Amount,
            target_amount: Some(30_000),
            target_rate: None,
            resolved_target_amount: Some(30_000),
        })
    }
}
