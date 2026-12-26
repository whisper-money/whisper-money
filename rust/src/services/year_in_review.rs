//! What a subscriber has built in the app over a year of their plan, in the reader's own language and
//! without a single amount: `App\Services\Subscriptions\YearInReview`.

use laravel::time::Timestamp;

use crate::enums::BankingConnectionStatus;
use crate::locale::Translations;
use crate::models::concerns::Archivable;
use crate::models::{Account, Achievement, BankingConnection, Budget, SavingsGoal, Transaction, User};
use crate::support::dates::app_date;
use crate::support::figures;

/// One line per thing there is any of, counting from `since` what is said to be this year's.
///
/// # Errors
///
/// Fails when the figures can't be counted.
pub async fn lines_for(
    user: &User,
    since: Timestamp,
    lines: &Translations,
    language: &str,
) -> laravel::Result<Vec<String>> {
    let added = || user.transactions().filter(Transaction::created_at.ge(since));
    let counts = [
        (
            "{1}:count account tracked|[2,*]:count accounts tracked",
            user.accounts().filter(Account::not_archived()).count().await?,
        ),
        (
            "{1}:count bank connection syncing on its own|[2,*]:count bank connections syncing on their own",
            user.banking_connections()
                .filter(BankingConnection::status.eq(BankingConnectionStatus::Active))
                .count()
                .await?,
        ),
        (
            "{1}:count transaction added this year|[2,*]:count transactions added this year",
            added().count().await?,
        ),
        (
            "{1}:count transaction categorized this year|[2,*]:count transactions categorized this year",
            added().filter(Transaction::category_id.is_not_null()).count().await?,
        ),
        (
            "{1}:count automation rule doing the sorting for you|[2,*]:count automation rules doing the sorting for you",
            user.automation_rules().count().await?,
        ),
        (
            "{1}:count budget|[2,*]:count budgets",
            user.budgets().filter(Budget::not_archived()).count().await?,
        ),
        (
            "{1}:count savings goal|[2,*]:count savings goals",
            user.savings_goals().filter(SavingsGoal::not_archived()).count().await?,
        ),
        (
            "{1}:count achievement unlocked this year|[2,*]:count achievements unlocked this year",
            user.achievements()
                .filter(Achievement::achieved_on.ge(app_date(since).first_of_month()))
                .count()
                .await?,
        ),
    ];

    Ok(figures::counted(counts, lines, language))
}
