//! The monthly balances the scheduler writes for accounts whose value follows a rule rather than a
//! bank: `loans:generate-balances` (the amortization schedule) and `real-estate:apply-revaluation`
//! (the owner's yearly revaluation rate, a twelfth of it each month).

use laravel::console::{Console, command};
use laravel::db::{self, col};
use laravel::model::create;
use laravel::time::civil::Date;

use crate::console::php_output;
use crate::enums::AccountType;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountBalance, LoanDetail, RealEstateDetail};
use crate::services::loan_amortization;
use crate::support::dates;

/// Generate monthly balance entries for loan accounts with amortization details
// @parity command:loans:generate-balances
#[command("loans:generate-balances")]
pub async fn generate_loan_balances(console: &mut Console) -> laravel::Result<u8> {
    php_output::info(console, "Generating monthly loan balances...");

    let has_detail = db::exists(LoanDetail::query().filter(col("loan_details.account_id").eq(col("accounts.id"))));
    let accounts = Account::query()
        .filter(Account::r#type.eq(AccountType::Loan) & has_detail & Account::not_deleted())
        .get()
        .await?;

    let today = dates::app_date(laravel::now().timestamp());
    let balance_date = today.first_of_month();
    let (mut generated, mut skipped) = (0, 0);

    for account in &accounts {
        let Some(detail) = LoanDetail::first_where(LoanDetail::account_id.eq(account.id)).await? else {
            continue;
        };
        let exists = AccountBalance::query()
            .filter(AccountBalance::account_id.eq(account.id) & AccountBalance::balance_date.eq(balance_date))
            .exists()
            .await?;
        if exists {
            skipped += 1;
            continue;
        }

        let projected = loan_amortization::balance_at(&detail, today).await?;
        create!(AccountBalance {
            account_id: account.id,
            balance_date: balance_date,
            balance: projected,
        })
        .await?;
        generated += 1;
        php_output::info(
            console,
            &format!("Generated balance for: {} ({projected} cents)", account.name),
        );
    }

    php_output::info(
        console,
        &format!("Generated {generated} balance entries, skipped {skipped} (already exist)"),
    );

    Ok(0)
}

/// Apply monthly revaluation to real estate accounts based on their annual revaluation percentage
// @parity command:real-estate:apply-revaluation
#[command("real-estate:apply-revaluation")]
pub async fn apply_real_estate_revaluation(console: &mut Console) -> laravel::Result<u8> {
    let details = RealEstateDetail::query()
        .filter(RealEstateDetail::revaluation_percentage.is_not_null() & col("revaluation_percentage").ne(0))
        .get()
        .await?;

    let today = dates::app_date(laravel::now().timestamp());
    let (mut applied, mut skipped) = (0, 0);

    for detail in &details {
        let account = Account::query()
            .filter(Account::id.eq(detail.account_id) & Account::not_deleted())
            .first()
            .await?;
        let latest = match &account {
            Some(account) => {
                AccountBalance::query()
                    .filter(AccountBalance::account_id.eq(account.id))
                    .order_by(AccountBalance::balance_date.desc())
                    .first()
                    .await?
            }
            None => None,
        };
        let (Some(account), Some(latest)) = (account, latest) else {
            skipped += 1;
            continue;
        };

        let percentage = detail
            .revaluation_percentage
            .as_ref()
            .map_or(0.0, |rate| rate.to_string().parse().unwrap_or(0.0));
        revalue(&account, today, revalued(latest.balance, percentage)).await?;
        applied += 1;
    }

    php_output::info(
        console,
        &format!("Revaluation applied to {applied} account(s), skipped {skipped}."),
    );

    Ok(0)
}

/// A twelfth of the yearly `percentage` applied to `balance`, rounded half away from zero as
/// PHP's `round()`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "PHP's (int) round() of a float"
)]
fn revalued(balance: i64, percentage: f64) -> i64 {
    let monthly_multiplier = (1.0 + percentage / 100.0).powf(1.0 / 12.0);

    (balance as f64 * monthly_multiplier).round() as i64
}

/// `updateOrCreate(['balance_date' => today], ['balance' => …])`: the day's row keeps its other
/// columns, and is left untouched when the balance is the same, as Eloquent skips a clean save.
async fn revalue(account: &Account, today: Date, balance: i64) -> laravel::Result<()> {
    let existing = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id) & AccountBalance::balance_date.eq(today))
        .first()
        .await?;

    match existing {
        Some(existing) if existing.balance == balance => {}
        Some(mut existing) => existing.update().balance(balance).await?,
        None => {
            create!(AccountBalance {
                account_id: account.id,
                balance_date: today,
                balance: balance,
            })
            .await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_of_a_yearly_rate_rounds_as_php_does() {
        assert_eq!(revalued(10_000_000, 6.0), 10_048_676);
        assert_eq!(revalued(20_000_000, -12.0), 19_788_075);
    }
}
