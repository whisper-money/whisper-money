//! The budget commands of `app/Console/Commands`.

use laravel::console::{Console, command};
use laravel::stream::TryStreamExt;

use crate::models::{Budget, BudgetPeriod};
use crate::services::budget_periods;

/// How far ahead of the owner's today the chain is kept (`PERIODS_KEPT_AHEAD`).
const PERIODS_KEPT_AHEAD: u64 = 2;

/// Generate upcoming budget periods and close completed ones.
///
/// Every running budget gets a period covering its owner's today when it has none (anchored on
/// today, so a long-dead chain restarts there), has its ended periods closed oldest first, which
/// rolls their leftovers forward, and is topped up to two periods ahead.
// @parity command:budgets:generate-periods
#[command("budgets:generate-periods")]
pub async fn generate_budget_periods(console: &mut Console) -> laravel::Result<()> {
    console.info("Generating budget periods...");
    let (mut generated, mut closed) = (0, 0);

    let mut pages = Budget::query()
        .filter(Budget::active())
        .order_by(Budget::id)
        .with(Budget::user)
        .chunk(100);
    while let Some(budgets) = pages.try_next().await? {
        for mut budget in budgets {
            let today = budget.owner_today();

            if budget.current_period().await?.is_none() {
                budget_periods::generate_period(&mut budget, None, Some(today), false).await?;
                generated += 1;
                console.info(format!("Generated initial period for budget: {}", budget.name));
            }

            let ended = BudgetPeriod::query()
                .filter(BudgetPeriod::budget_id.eq(budget.id) & BudgetPeriod::end_date.lt(today))
                .order_by(BudgetPeriod::start_date)
                .get()
                .await?;
            for period in &ended {
                budget_periods::close_period(&mut budget, period).await?;
                closed += 1;
            }

            let ahead = budget
                .periods()
                .filter(BudgetPeriod::start_date.gt(today))
                .count()
                .await?;
            if ahead < PERIODS_KEPT_AHEAD {
                budget_periods::generate_period(&mut budget, None, None, false).await?;
                generated += 1;
            }
        }
    }

    console.info(format!("Generated {generated} new periods"));
    console.info(format!("Closed {closed} completed periods"));

    Ok(())
}
