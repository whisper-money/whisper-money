//! The `budget_periods` table: `App\Models\BudgetPeriod`.

use laravel::db::Condition;
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::models::{Budget, BudgetTransaction, model_date};

/// A row of `budget_periods`: one window of a budget, with its limit and what carried over into it.
#[model]
pub struct BudgetPeriod {
    pub id: Uuid,
    pub budget_id: Uuid,
    pub start_date: Date,
    pub end_date: Date,
    #[default]
    pub allocated_amount: i64,
    #[default]
    pub processing_historical: bool,
    #[default]
    pub carried_over_amount: i64,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[default]
    pub close_to_limit_notified: bool,
    #[default]
    pub over_limit_notified: bool,

    #[belongs_to]
    pub budget: BelongsTo<Budget>,
    #[has_many]
    pub budget_transactions: HasMany<BudgetTransaction>,
}

impl BudgetPeriod {
    /// Total spent in the period, in minor units: budget transactions store expenses positive.
    ///
    /// # Errors
    ///
    /// Fails when the budget transactions can't be read.
    pub async fn spent_amount(&self) -> laravel::Result<i64> {
        Ok(self
            .budget_transactions()
            .sum::<i64>(BudgetTransaction::amount)
            .await?
            .unwrap_or_default())
    }

    /// What is left of the limit. Ignores `carried_over_amount` on purpose: the cards, the chart
    /// and the alerts all judge a period against its allocated amount alone.
    ///
    /// # Errors
    ///
    /// Fails when the budget transactions can't be read.
    pub async fn remaining_amount(&self) -> laravel::Result<i64> {
        Ok(self.allocated_amount - self.spent_amount().await?)
    }

    /// Periods sharing at least one day with `from..=to` (`scopeOverlapping`).
    #[must_use]
    pub fn overlapping(from: Date, to: Date) -> Condition {
        Self::start_date.le(to) & Self::end_date.ge(from)
    }

    /// Periods that include `day` (`scopeCovering`).
    #[must_use]
    pub fn covering(day: Date) -> Condition {
        Self::overlapping(day, day)
    }
}

/// PHP's `modify('+1 month')`, which overflows a short month: 31 January gives 3 March.
fn month_later_with_overflow(day: Date) -> Date {
    day.first_of_month()
        .saturating_add(1.month())
        .saturating_add(i64::from(day.day() - 1).days())
}

/// `Database\Factories\BudgetPeriodFactory`: a month-long window starting within a month of today.
#[factory(BudgetPeriod)]
pub struct BudgetPeriodFactory;

impl BudgetPeriodFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<BudgetPeriod> {
        let today = laravel::now().date();
        let start_date = fake.date_between(today.saturating_sub(1.month()), today.saturating_add(1.month()));

        create!(BudgetPeriod {
            budget: Budget::factory(),
            start_date,
            end_date: month_later_with_overflow(start_date),
            carried_over_amount: 0,
        })
    }
}
