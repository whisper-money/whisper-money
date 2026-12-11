//! `App\Http\Controllers\OnboardingController` and `OnboardingImportLinkController`: the flow every
//! new user goes through after signing up, from the first question to the dashboard.
//!
//! The reveal, the summary and the target step (`/onboarding/reveal`, `/onboarding/summary`,
//! `/onboarding/target`) aren't ported yet: they need `OnboardingRevealService`,
//! `OnboardingSummaryService` and `BudgetService` (B12b).

pub mod answers;
pub mod categorization;
pub mod completion;
pub mod currency;
pub mod import_link;
pub mod quick_expenses;
pub mod sync_status;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::actions::create_new_user::signup_plan;
use crate::config::subscriptions::Subscriptions;
use crate::enums::BankingConnectionStatus;
use crate::features::gate_copy_arm_for;
use crate::http::handlers::transactions::categorize::uncategorized;
use crate::http::handlers::{accounts, translate};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Bank, BankingConnection, Category, Transaction, User};
use crate::support::timezone;

/// Steps a deep link may land on directly via `?step=`.
const VALID_STEPS: &[&str] = &[
    "promise",
    "goal",
    "today",
    "guess",
    "plan",
    "create-account",
    "import-transactions",
    "import-balances",
    "syncing",
    "reveal",
    "ai-suggestions",
    "categorize-transactions",
    "target",
    "complete",
];

#[laravel::query]
pub struct StepQuery {
    step: Option<Value>,
}

// @parity route:GET /onboarding
// @parity inertia:onboarding/index
pub async fn index(Authenticated(user): Authenticated<User>, Query(query): Query<StepQuery>) -> laravel::Result<Page> {
    let banks = Bank::query()
        .filter(Bank::available_for(&user) & Bank::not_deleted())
        .order_by(Bank::name)
        .get()
        .await?;
    let categories = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .order_by(Category::name)
        .get()
        .await?;
    let subscriptions = Subscriptions::current().await?;

    // Nothing to hide or warn about when nothing is paid, so a hand-typed `?plan=` on a
    // self-hosted instance changes nothing.
    let signup_plan = if subscriptions.enabled {
        signup_plan(user.signup_plan.as_deref())
    } else {
        None
    };
    let is_free_signup = signup_plan == Some("free");

    // A free-plan signup never sees the AI step, so a deep link must not drop them onto it either.
    let initial_step = query
        .step
        .as_ref()
        .and_then(Value::as_str)
        .filter(|step| VALID_STEPS.contains(step) && !(is_free_signup && *step == "ai-suggestions"));

    // Only drawn for someone the bank and broker gate can reach: nothing is sold on a self-hosted
    // instance, and a free-plan signup is never offered a connection.
    let gate_copy_arm = if subscriptions.enabled && !is_free_signup {
        gate_copy_arm_for(&user).await?
    } else {
        None
    };

    Ok(inertia::render(
        "onboarding/index",
        props! {
            banks => banks,
            accounts => hub_accounts(&user).await?,
            categories => categories,
            transactions => uncategorized(&user).await?,
            // The categorize step is skipped when nothing real came in: the estimates typed
            // during onboarding arrive already sorted.
            hasRealTransactions => user.transactions().filter(Transaction::without_estimates()).exists().await?,
            rulesFiledTransactions => user
                .transactions()
                .filter(Transaction::categorized_by_rule_id.is_not_null())
                .exists()
                .await?,
            initialStep => initial_step,
            onboardingAnswers => user.onboarding_answers.clone().unwrap_or_else(|| json!([])),
            signupPlan => signup_plan,
            pendingMapping => pending_mapping(&user).await?,
            timezoneCountry => user.timezone.as_deref().and_then(timezone::country_of),
            gateCopyArm => gate_copy_arm,
            asksToPayOnlyWithData => subscriptions.second_offer && subscriptions.enabled,
        },
    ))
}

/// One of the user's accounts a file or a typed figure can go into: 404 for an account that isn't
/// theirs, 422 for one that takes no movements by hand (connected to a bank, or balance only).
async fn manual_account(user: &User, id: &str) -> laravel::Result<Account> {
    let id: Uuid = id.parse().ok().or_abort(404)?;
    let account: Account = user
        .accounts()
        .filter(Account::id.eq(id))
        .first()
        .await?
        .or_abort(404)?;

    if !account.accepts_manual_movements() {
        laravel::abort!(422, "{}", translate("This account cannot take transactions."));
    }

    Ok(account)
}

/// The user's accounts with their bank and `iban_tail` appended: only the hub needs it, so it is
/// asked for here rather than appended to every account the app serializes.
async fn hub_accounts(user: &User) -> laravel::Result<Vec<Value>> {
    let accounts = user
        .accounts()
        .with((Account::bank, Account::real_estate_detail))
        .get()
        .await?;

    accounts
        .iter()
        .map(|account| {
            let mut listed = accounts::listed(account)?;
            if let Some(fields) = listed.as_object_mut() {
                // The appended attributes come before the relations, as in PHP's `toArray()`.
                let bank = fields.shift_remove("bank");
                fields.insert("iban_tail".to_owned(), json!(account.iban_tail()));
                if let Some(bank) = bank {
                    fields.insert("bank".to_owned(), bank);
                }
            }
            Ok(listed)
        })
        .collect()
}

/// The bank connection still waiting for the user to say which of its accounts to keep, if there
/// is one. Only ever one is offered: the hub is a single screen.
async fn pending_mapping(user: &User) -> laravel::Result<Option<Value>> {
    let connections = user
        .banking_connections()
        .filter(BankingConnection::status.eq(BankingConnectionStatus::AwaitingMapping))
        .order_by(BankingConnection::created_at)
        .get()
        .await?;

    Ok(connections.iter().find_map(|connection| {
        let accounts = mappable_pending_accounts(connection);
        (!accounts.is_empty()).then(|| {
            json!({
                "connection_id": connection.id,
                "bank_name": connection.aspsp_name,
                "bank_logo": connection.aspsp_logo,
                "accounts": accounts.iter().map(|account| json!({
                    "uid": account["uid"],
                    "name": account_name(account, &translate("Bank Account")),
                    "iban": account.pointer("/account_id/iban").cloned().unwrap_or(Value::Null),
                    "currency": account.get("currency").cloned().unwrap_or(Value::Null),
                })).collect::<Vec<_>>(),
            })
        })
    }))
}

/// The pending accounts the user can map: those the provider gave a `uid` to sync them by
/// (`BankingConnection::mappablePendingAccounts`).
fn mappable_pending_accounts(connection: &BankingConnection) -> Vec<&Value> {
    connection
        .pending_accounts_data
        .as_ref()
        .and_then(Value::as_array)
        .map(|accounts| {
            accounts
                .iter()
                .filter(|account| !is_empty(account.get("uid")))
                .collect()
        })
        .unwrap_or_default()
}

/// PHP's `empty()` of a JSON value.
fn is_empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::Bool(flag)) => !flag,
        Some(Value::String(text)) => text.is_empty() || text == "0",
        Some(Value::Number(number)) => number.as_f64() == Some(0.0),
        Some(Value::Array(items)) => items.is_empty(),
        Some(Value::Object(_)) => false,
    }
}

/// What to call an account a bank just handed over: `AccountNameFormatter::format()`. The bank's
/// `product` before the holder's `name`, a shouted one title-cased, then the IBAN as written, then
/// `fallback`.
fn account_name(account: &Value, fallback: &str) -> String {
    let candidate = ["product", "name"]
        .iter()
        .map(|key| php_string(account.get(*key)).trim().to_owned())
        .find(|candidate| !candidate.is_empty());
    if let Some(name) = candidate {
        return if name.chars().any(char::is_lowercase) {
            name
        } else {
            title_case(&name)
        };
    }

    let iban = php_string(account.pointer("/account_id/iban")).trim().to_owned();
    if iban.is_empty() { fallback.to_owned() } else { iban }
}

/// `(string)` of a JSON scalar.
fn php_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(true)) => "1".to_owned(),
        _ => String::new(),
    }
}

/// `mb_convert_case($name, MB_CASE_TITLE)`: a letter after a cased one is lowered, any other is
/// title-cased; an apostrophe doesn't break a word.
fn title_case(name: &str) -> String {
    let mut titled = String::with_capacity(name.len());
    let mut in_word = false;
    for character in name.chars() {
        if in_word {
            titled.extend(character.to_lowercase());
        } else {
            titled.extend(character.to_uppercase());
        }
        if character.is_alphabetic() {
            in_word = true;
        } else if !matches!(character, '\'' | '’') {
            in_word = false;
        }
    }
    titled
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::account_name;

    #[test]
    fn names_an_account_as_the_bank_does() {
        assert_eq!(
            account_name(&json!({"product": "CUENTA EXPANSION", "name": "ANA"}), "Bank Account"),
            "Cuenta Expansion"
        );
        assert_eq!(
            account_name(&json!({"name": "Cuenta Nómina"}), "Bank Account"),
            "Cuenta Nómina"
        );
        assert_eq!(
            account_name(
                &json!({"product": " ", "account_id": {"iban": "ES12 3456"}}),
                "Bank Account"
            ),
            "ES12 3456"
        );
        assert_eq!(account_name(&json!({}), "Bank Account"), "Bank Account");
    }
}
