//! The savings goal commands of `app/Console/Commands`.

use laravel::console::{Console, command};
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;

use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{SavingsGoal, User};
use crate::services::savings_goals::notifier;
use crate::services::savings_goals::periods::{self, Targets};

/// Opens the current month of every monthly savings goal, closes the months that are over and
/// sends their notices (`GenerateSavingsGoalPeriods`). A goal or a user that fails is reported and
/// holds back nobody else; a notice that fails is retried on the next run.
// @parity command:savings-goals:generate-periods
#[command("savings-goals:generate-periods")]
pub async fn generate_savings_goal_periods(console: &mut Console) -> laravel::Result<()> {
    let running = SavingsGoal::monthly() & SavingsGoal::not_archived() & SavingsGoal::not_deleted();
    let mut closed = 0;

    // Archived goals stopped counting, so they get no further months.
    let mut pages = SavingsGoal::query()
        .filter(running.clone())
        .order_by(SavingsGoal::id)
        .with(SavingsGoal::user)
        .chunk(100);
    while let Some(goals) = pages.try_next().await? {
        for goal in goals {
            match periods::advance(&mut Targets::default(), &goal).await {
                Ok(count) => closed += count,
                Err(error) => laravel::report(error),
            }
            // Apart from the close: a notice that fails must not keep the goal's months from
            // moving on.
            if let Err(error) = notifier::announce(&goal).await {
                laravel::report(error);
            }
        }
    }

    // One reminder per user, listing every goal of theirs that is behind.
    let owners: Vec<Uuid> = SavingsGoal::query()
        .filter(running)
        .distinct()
        .pluck(SavingsGoal::user_id)
        .await?;
    if !owners.is_empty() {
        let mut users = User::query()
            .filter(User::id.is_in(owners) & User::not_deleted())
            .order_by(User::id)
            .chunk(100);
        while let Some(page) = users.try_next().await? {
            for user in page {
                if let Err(error) = notifier::remind(&user).await {
                    laravel::report(error);
                }
            }
        }
    }

    console.info(format!("Closed {closed} monthly savings goal periods"));

    Ok(())
}
