//! `App\Http\Controllers\OnboardingController` and `OnboardingImportLinkController`: the flow every
//! new user goes through after signing up, from the first question to the dashboard.

pub mod answers;
pub mod categorization;
pub mod completion;
pub mod currency;
pub mod import_link;
pub mod quick_expenses;
pub mod reveal;
pub mod summary;
pub mod sync_status;
pub mod target;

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
use crate::services::banking::account_name;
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
        let accounts = connection.mappable_pending_accounts();
        (!accounts.is_empty()).then(|| {
            json!({
                "connection_id": connection.id,
                "bank_name": connection.aspsp_name,
                "bank_logo": connection.aspsp_logo,
                "accounts": accounts.iter().map(|account| json!({
                    "uid": account["uid"],
                    "name": account_name::format(account, &translate("Bank Account")),
                    "iban": account.pointer("/account_id/iban").cloned().unwrap_or(Value::Null),
                    "currency": account.get("currency").cloned().unwrap_or(Value::Null),
                })).collect::<Vec<_>>(),
            })
        })
    }))
}
