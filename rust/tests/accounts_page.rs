//! `App\Http\Controllers\AccountController` (the accounts page, its order, visibility and archive),
//! `App\Actions\SetAccountArchived` and the middleware in front of the app's pages, ported from
//! `tests/Feature/AccountControllerTest.php`, `Onboarding/OnboardingMiddlewareTest.php` and
//! `SubscriptionTest.php`.

use app::enums::{AccountType, BankingConnectionStatus, CategoryType};
use app::models::concerns::SoftDeletes;
use app::models::{
    Account, AccountBalance, AiConsent, BankingConnection, Category, CreditCardDetail, Transaction, User,
};
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde_json::json;

use crate::support::QueryLog;

async fn onboarded_user() -> laravel::Result<User> {
    User::factory().onboarded().create().await
}

async fn fresh(account: &Account) -> laravel::Result<Account> {
    Ok(Account::find(account.id).await?.expect("the account"))
}

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[laravel::test]
async fn guests_are_sent_to_sign_up_from_the_accounts_page(app: Application) {
    app.get("/accounts")
        .await
        .assert_redirect_to("http://localhost/register");
}

#[laravel::test]
async fn the_accounts_page_lists_the_live_accounts_in_order(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let third = create!(Account::factory() { user_id: user.id, name: "Third", position: 2_u32 }).await?;
    let first = create!(Account::factory() { user_id: user.id, name: "First", position: 0_u32 }).await?;
    let second = create!(Account::factory() { user_id: user.id, name: "Second", position: 1_u32 }).await?;
    create!(Account::factory().archived() { user_id: user.id }).await?;
    Account::factory().create().await?;

    app.get("/accounts")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Accounts/Index")
        .has_count("accounts", 3)
        .equals("accounts.0.id", first.id.to_string())
        .equals("accounts.1.id", second.id.to_string())
        .equals("accounts.2.id", third.id.to_string());

    Ok(())
}

#[laravel::test]
async fn the_accounts_page_serializes_the_standard_field_set(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    create!(Account::factory() { user_id: user.id, iban: "ES9121000418450200051332" }).await?;

    app.get("/accounts")
        .acting_as(&user)
        .await
        .assert_inertia()
        .first("accounts", |account| {
            account
                .has("id")
                .has("name")
                .has("type")
                .has("currency_code")
                .has("banking_connection_id")
                .has("external_account_id")
                .has("linked_at")
                .has("bank")
                .has("linked_loan_account_id")
                .has("archived_at")
                .has("ownership_percentage")
                .has("ownership_applies_to_balance")
        });

    Ok(())
}

#[laravel::test]
async fn the_accounts_page_lists_the_archived_accounts_apart(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let live = create!(Account::factory() { user_id: user.id }).await?;
    let a_month_ago = laravel::now().timestamp() - laravel::time::SignedDuration::from_hours(24 * 30);
    let older = create!(Account::factory() { user_id: user.id, name: "Older", archived_at: a_month_ago }).await?;
    let newer = create!(Account::factory().archived() { user_id: user.id, name: "Newer" }).await?;

    app.get("/accounts")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("accounts", 1)
        .equals("accounts.0.id", live.id.to_string())
        .has_count("archivedAccounts", 2)
        .equals("archivedAccounts.0.id", newer.id.to_string())
        .equals("archivedAccounts.1.id", older.id.to_string())
        .first("archivedAccounts", |account| {
            account
                .has("id")
                .has("name")
                .has("type")
                .has("currency_code")
                .has("archived_at")
                .has("bank")
        });

    Ok(())
}

#[laravel::test]
async fn the_accounts_page_defers_each_accounts_metrics(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let today = user.local_today();
    let checking = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "USD",
    })
    .await?;
    let investment = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Investment,
        currency_code: "USD",
    })
    .await?;
    let last_month = today.first_of_month().yesterday()?.first_of_month();
    for (account, day, balance, invested) in [
        (&checking, last_month, 100_000, None),
        (&checking, today.first_of_month(), 150_000, None),
        (&investment, today.first_of_month(), 120_000, Some(80_000)),
    ] {
        create!(AccountBalance::factory() {
            account_id: account.id,
            balance_date: day,
            balance,
            invested_amount: invested,
        })
        .await?;
    }

    let page = app.get("/accounts").acting_as(&user).await.assert_inertia();
    page.missing("accountMetrics").missing("creditCardUsage");

    let checking_metrics = format!("accountMetrics.{}", checking.id);
    let investment_metrics = format!("accountMetrics.{}", investment.id);
    page.load_deferred_props()
        .await
        .equals(&format!("{checking_metrics}.currentBalance"), 150_000)
        .equals(&format!("{checking_metrics}.previousBalance"), 100_000)
        .equals(&format!("{checking_metrics}.diff"), 50_000)
        .equals(&format!("{checking_metrics}.investedAmount"), json!(null))
        .has_count(&format!("{checking_metrics}.history"), 13)
        .equals(&format!("{investment_metrics}.currentBalance"), 120_000)
        .equals(&format!("{investment_metrics}.investedAmount"), 80_000);

    Ok(())
}

/// A balance kept in another currency is converted with the rates of the month's last day.
#[laravel::test]
async fn the_metrics_convert_a_foreign_balance_to_the_users_currency(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let today = user.local_today();
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    create!(AccountBalance::factory() { account_id: account.id, balance_date: today, balance: 100_000 }).await?;
    let month_end: Date = today.last_of_month().min(laravel::now().date());
    create!(app::models::ExchangeRate {
        base_currency: "usd",
        date: month_end,
        rates: json!({ "eur": 0.8 }),
    })
    .await?;

    app.get("/accounts")
        .acting_as(&user)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .equals(&format!("accountMetrics.{}.currentBalance", account.id), 125_000);

    Ok(())
}

#[laravel::test]
async fn users_reorder_their_own_accounts_only(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let a = create!(Account::factory() { user_id: user.id, position: 0_u32 }).await?;
    let b = create!(Account::factory() { user_id: user.id, position: 1_u32 }).await?;
    let c = create!(Account::factory() { user_id: user.id, position: 2_u32 }).await?;
    let other = Account::factory().create().await?;

    app.patch("/accounts/reorder")
        .acting_as(&user)
        .json(json!({ "ids": [c.id, a.id, b.id] }))
        .await
        .assert_redirect();

    assert_eq!(fresh(&c).await?.position, 0);
    assert_eq!(fresh(&a).await?.position, 1);
    assert_eq!(fresh(&b).await?.position, 2);

    app.patch("/accounts/reorder")
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form([("ids[]", other.id.to_string())])
        .await
        .assert_redirect_back_with_errors(&["ids.0"]);
    assert_eq!(fresh(&other).await?.position, 0);

    Ok(())
}

#[laravel::test]
async fn reordering_leaves_deleted_accounts_where_they_were(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let live = create!(Account::factory() { user_id: user.id, position: 0_u32 }).await?;
    let deleted = create!(Account::factory() {
        user_id: user.id,
        position: 5_u32,
        deleted_at: Some(laravel::now().timestamp()),
    })
    .await?;

    app.patch("/accounts/reorder")
        .acting_as(&user)
        .json(json!({ "ids": [deleted.id.to_string().to_uppercase(), live.id] }))
        .await
        .assert_redirect();

    assert_eq!(fresh(&deleted).await?.position, 5);
    assert_eq!(fresh(&live).await?.position, 1);

    Ok(())
}

#[laravel::test]
async fn users_toggle_the_dashboard_visibility_of_their_own_accounts(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let other = Account::factory().create().await?;
    let url = format!("/accounts/{}/visibility", account.id);

    app.patch(&url)
        .acting_as(&user)
        .json(json!({ "hidden": true }))
        .await
        .assert_redirect();
    assert!(fresh(&account).await?.hidden_on_dashboard);

    app.patch(&url)
        .acting_as(&user)
        .json(json!({ "hidden": false }))
        .await
        .assert_redirect();
    assert!(!fresh(&account).await?.hidden_on_dashboard);

    app.patch(&url)
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(Vec::<(&str, &str)>::new())
        .await
        .assert_redirect_back_with_errors(&["hidden"]);

    app.patch(format!("/accounts/{}/visibility", other.id))
        .acting_as(&user)
        .json(json!({ "hidden": true }))
        .await
        .assert_forbidden();
    assert!(!fresh(&other).await?.hidden_on_dashboard);

    Ok(())
}

#[laravel::test]
async fn archiving_records_the_moment_and_unarchiving_clears_it(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, hidden_on_dashboard: true }).await?;
    let other = Account::factory().create().await?;
    let url = format!("/accounts/{}/archived", account.id);

    app.patch(&url)
        .acting_as(&user)
        .json(json!({ "archived": true }))
        .await
        .assert_redirect();
    let archived = fresh(&account).await?;
    assert!(archived.archived_at.is_some());
    assert!(archived.hidden_on_dashboard);

    app.patch(&url)
        .acting_as(&user)
        .from("http://localhost/accounts")
        .json(json!({ "archived": false }))
        .await
        .assert_redirect_to("http://localhost/accounts");
    assert!(fresh(&account).await?.archived_at.is_none());

    app.patch(format!("/accounts/{}/archived", other.id))
        .acting_as(&user)
        .json(json!({ "archived": true }))
        .await
        .assert_forbidden();
    assert!(fresh(&other).await?.archived_at.is_none());

    Ok(())
}

fn app_with_enable_banking() -> Application {
    crate::support::with_enable_banking(app::testing::configure()).create()
}

#[laravel::test(app = app_with_enable_banking)]
async fn archiving_a_connected_account_detaches_it_and_revokes_a_connection_nothing_else_uses(
    app: Application,
) -> laravel::Result<()> {
    let provider = http::fake().with("api.enablebanking.com/sessions/*", json!({}));
    let user = onboarded_user().await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        banking_connection_id: connection.id,
        external_account_id: "ext-1",
    })
    .await?;

    app.patch(format!("/accounts/{}/archived", account.id))
        .acting_as(&user)
        .json(json!({ "archived": true }))
        .await
        .assert_redirect();

    let account = fresh(&account).await?;
    assert!(account.archived_at.is_some());
    assert_eq!(account.banking_connection_id, None);
    assert_eq!(account.external_account_id, None);
    let connection = BankingConnection::find(connection.id).await?.expect("the connection");
    assert!(connection.is_deleted());
    assert_eq!(connection.status, BankingConnectionStatus::Revoked);
    let sent = provider.sent();
    let revoked: Vec<_> = sent
        .iter()
        .map(|request| (request.method().to_string(), request.url().to_string()))
        .collect();
    let session = connection.session_id.expect("a session");
    assert_eq!(
        revoked,
        [(
            "DELETE".to_owned(),
            format!("https://api.enablebanking.com/sessions/{session}")
        )]
    );

    Ok(())
}

#[laravel::test]
async fn archiving_a_connected_account_keeps_the_connection_for_its_siblings(app: Application) -> laravel::Result<()> {
    let provider = http::fake();
    let user = onboarded_user().await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;
    let archived = create!(Account::factory() { user_id: user.id, banking_connection_id: connection.id }).await?;
    let sibling = create!(Account::factory() { user_id: user.id, banking_connection_id: connection.id }).await?;

    app.patch(format!("/accounts/{}/archived", archived.id))
        .acting_as(&user)
        .json(json!({ "archived": true }))
        .await
        .assert_redirect();
    provider.assert_nothing_sent();

    assert_eq!(fresh(&archived).await?.banking_connection_id, None);
    assert_eq!(fresh(&sibling).await?.banking_connection_id, Some(connection.id));
    let connection = BankingConnection::find(connection.id).await?.expect("the connection");
    assert_eq!(connection.status, BankingConnectionStatus::Active);

    app.patch(format!("/accounts/{}/archived", archived.id))
        .acting_as(&user)
        .json(json!({ "archived": false }))
        .await
        .assert_redirect();
    assert_eq!(fresh(&sibling).await?.banking_connection_id, Some(connection.id));

    Ok(())
}

#[laravel::test]
async fn a_user_who_has_not_finished_the_onboarding_is_sent_to_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().not_onboarded().create().await?;

    app.get("/accounts")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/onboarding");

    Ok(())
}

#[laravel::test]
async fn an_unverified_user_is_asked_to_verify_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().unverified().create().await?;

    app.get("/accounts")
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/email/verify");

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn the_paywall_waits_until_it_was_seen_and_nothing_is_held(app: Application) -> laravel::Result<()> {
    let unsubscribed = onboarded_user().await?;
    app.get("/accounts")
        .acting_as(&unsubscribed)
        .await
        .assert_redirect_to("http://localhost/subscribe");

    let after_paywall = User::factory().onboarded().paywall_seen().create().await?;
    app.get("/accounts").acting_as(&after_paywall).await.assert_ok();

    let with_bank = User::factory().onboarded().paywall_seen().create().await?;
    create!(BankingConnection::factory() { user_id: with_bank.id }).await?;
    app.get("/accounts")
        .acting_as(&with_bank)
        .await
        .assert_redirect_to("http://localhost/subscribe");

    let subscriber = User::factory().onboarded().subscribed("active").create().await?;
    create!(BankingConnection::factory() { user_id: subscriber.id }).await?;
    app.get("/accounts").acting_as(&subscriber).await.assert_ok();

    let past_due = User::factory().onboarded().subscribed("past_due").create().await?;
    app.get("/accounts").acting_as(&past_due).await.assert_ok();

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn an_ai_consent_counts_only_alongside_a_subscription(app: Application) -> laravel::Result<()> {
    let consented = User::factory().onboarded().paywall_seen().create().await?;
    create!(AiConsent::factory() { user_id: consented.id }).await?;
    app.get("/accounts").acting_as(&consented).await.assert_ok();

    let canceled = User::factory()
        .onboarded()
        .paywall_seen()
        .former_subscriber()
        .create()
        .await?;
    create!(AiConsent::factory() { user_id: canceled.id }).await?;
    app.get("/accounts")
        .acting_as(&canceled)
        .await
        .assert_redirect_to("http://localhost/subscribe");

    Ok(())
}

#[laravel::test]
async fn without_subscriptions_the_paywall_never_shows(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    create!(BankingConnection::factory() { user_id: user.id }).await?;
    create!(Transaction::factory() { user_id: user.id }).await?;

    app.get("/accounts").acting_as(&user).await.assert_ok();

    Ok(())
}

async fn card_with_purchase(user: &User, purchase: i64, limit: Option<i64>) -> laravel::Result<()> {
    let card = create!(Account::factory().credit_card() { user_id: user.id, currency_code: "EUR" }).await?;
    if let Some(credit_limit) = limit {
        create!(CreditCardDetail::factory() {
            account_id: card.id,
            statement_closing_date: None::<Date>,
            payment_due_date: None::<Date>,
            credit_limit,
        })
        .await?;
    }
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: card.id,
        category_id: Some(category.id),
        currency_code: "EUR",
        amount: -purchase,
        transaction_date: date(2026, 4, 10),
    })
    .await?;

    Ok(())
}

#[laravel::test]
async fn the_usage_of_every_card_is_worked_out_in_one_query_each(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-04-15T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    card_with_purchase(&user, 1_000, Some(300_000)).await?;
    let log = QueryLog::start();
    let count_queries = async |cards: usize| {
        let page = app.get("/accounts").acting_as(&user).await.assert_inertia();
        log.take();
        let page = page.reload_only(&["creditCardUsage"]).await;
        page.satisfies(
            "creditCardUsage",
            |usage: serde_json::Map<String, serde_json::Value>| usage.len() == cards,
        );

        log.take()
    };

    // The first visit of the day records the streak; measure after it.
    count_queries(1).await;
    let with_one_card = count_queries(1).await;
    card_with_purchase(&user, 2_000, Some(300_000)).await?;
    card_with_purchase(&user, 3_000, None).await?;
    let with_three_cards = count_queries(3).await;

    assert_eq!(with_three_cards.len(), with_one_card.len() + 2, "{with_three_cards:#?}");

    Ok(())
}
