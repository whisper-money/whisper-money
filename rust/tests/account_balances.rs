//! `App\Http\Controllers\AccountBalanceController`, ported from
//! `tests/Feature/AccountBalanceControllerTest.php` and `AccountBalanceBulkStoreTest.php`.

use app::enums::AccountType;
use app::models::{Account, AccountBalance, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use serde_json::json;

async fn account_of(user: &User, kind: AccountType) -> laravel::Result<Account> {
    create!(Account::factory().of_type(kind) { user_id: user.id }).await
}

async fn balances_of(account: &Account) -> laravel::Result<Vec<AccountBalance>> {
    account.balances().order_by(AccountBalance::balance_date).get().await
}

#[laravel::test]
async fn the_current_balance_is_written_on_the_owners_day(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Investment).await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: user.local_today(),
        balance: 100,
        invested_amount: 50_i64,
        derived: true
    })
    .await?;

    app.put(format!("/api/accounts/{}/balance/current", account.id))
        .acting_as(&user)
        .json(json!({ "balance": 600_000 }))
        .await
        .assert_ok()
        .assert_json_path("data.balance", 600_000)
        .assert_json_path("data.balance_date", user.local_today().to_string());

    let balances = balances_of(&account).await?;
    assert_eq!(balances.len(), 1);
    assert_eq!(
        (balances[0].balance, balances[0].invested_amount, balances[0].derived),
        (600_000, Some(50), false)
    );

    Ok(())
}

#[laravel::test]
async fn a_balance_is_stored_for_a_day(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Investment).await?;

    app.post(format!("/api/accounts/{}/balances", account.id))
        .acting_as(&user)
        .json(json!({ "balance_date": "2026-01-31", "balance": 300_000, "invested_amount": 250_000 }))
        .await
        .assert_created()
        .assert_json_path("data.balance_date", "2026-01-31")
        .assert_json_path("data.invested_amount", 250_000);

    app.get(format!("/api/accounts/{}/balances", account.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("total", 1)
        .assert_json_path("per_page", 50)
        .assert_json_path("data.0.balance", 300_000);

    Ok(())
}

#[laravel::test]
async fn a_balance_is_refused_what_the_form_requests_refuse(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Savings).await?;
    let card = account_of(&user, AccountType::CreditCard).await?;

    app.put(format!("/api/accounts/{}/balance/current", account.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.balance.0", "The balance is required.");

    app.post(format!("/api/accounts/{}/balances", account.id))
        .acting_as(&user)
        .json(json!({ "balance_date": "2026-01-31", "balance": 123.45 }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.balance.0", "The balance must be an integer.");

    app.post(format!("/api/accounts/{}/balances", card.id))
        .acting_as(&user)
        .json(json!({ "balance_date": "2026-01-31", "balance": 50_000 }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.balance.0", AccountType::NO_BALANCE_MESSAGE);

    // Another user's card is a 403, so its type isn't revealed by a validation error first.
    app.post(format!("/api/accounts/{}/balances", card.id))
        .acting_as(&User::factory().create().await?)
        .json(json!({ "balance_date": "2026-01-31", "balance": 50_000 }))
        .await
        .assert_forbidden();

    assert!(balances_of(&card).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_balance_is_deleted_only_from_its_own_account(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Savings).await?;
    let other = account_of(&user, AccountType::Savings).await?;
    let balance = create!(AccountBalance::factory() { account_id: account.id }).await?;

    app.delete(format!("/api/accounts/{}/balances/{}", other.id, balance.id))
        .acting_as(&user)
        .await
        .assert_not_found();
    app.delete(format!("/api/accounts/{}/balances/{}", account.id, balance.id))
        .acting_as(&User::factory().create().await?)
        .await
        .assert_forbidden();
    app.delete(format!("/api/accounts/{}/balances/{}", account.id, balance.id))
        .acting_as(&user)
        .await
        .assert_no_content();

    assert!(AccountBalance::find(balance.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn many_days_are_written_at_once_the_last_of_a_day_winning(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Investment).await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: date(2026, 1, 2),
        balance: 1,
        invested_amount: 700_i64
    })
    .await?;

    app.post(format!("/api/accounts/{}/balances/bulk", account.id))
        .acting_as(&user)
        .json(json!({ "balances": [
            { "balance_date": "2026-01-01", "balance": 1000, "invested_amount": 900 },
            { "balance_date": "2026-01-02", "balance": 1100 },
            { "balance_date": "2026-01-01T10:00:00", "balance": 2000, "invested_amount": 950 },
        ] }))
        .await
        .assert_created()
        .assert_json_path("written", 2);

    let balances = balances_of(&account).await?;
    let written: Vec<_> = balances
        .iter()
        .map(|balance| (balance.balance_date, balance.balance, balance.invested_amount))
        .collect();
    assert_eq!(
        written,
        [(date(2026, 1, 1), 2000, Some(950)), (date(2026, 1, 2), 1100, Some(700))]
    );

    Ok(())
}

#[laravel::test]
async fn five_thousand_days_fit_in_one_request_and_no_more(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Checking).await?;
    let start = date(2000, 1, 1);
    let rows = |count: i64| {
        (0..count)
            .map(|day| json!({ "balance_date": start.saturating_add(day.days()).to_string(), "balance": day }))
            .collect::<Vec<_>>()
    };

    app.post(format!("/api/accounts/{}/balances/bulk", account.id))
        .acting_as(&user)
        .json(json!({ "balances": rows(5001) }))
        .await
        .assert_unprocessable()
        .assert_invalid(&["balances"]);

    app.post(format!("/api/accounts/{}/balances/bulk", account.id))
        .acting_as(&user)
        .json(json!({ "balances": rows(5000) }))
        .await
        .assert_created()
        .assert_json_path("written", 5000);

    Ok(())
}

#[laravel::test]
async fn a_bulk_row_error_names_the_field(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Checking).await?;

    let response = app
        .post(format!("/api/accounts/{}/balances/bulk", account.id))
        .acting_as(&user)
        .json(json!({ "balances": [
            { "balance_date": "2026-01-01", "balance": 1000 },
            { "balance_date": "not a date", "balance": 1000 },
            { "balance_date": "262004-08-10", "balance": 10.5 },
        ] }))
        .await;

    assert_eq!(
        response.json()["errors"]["balances.1.balance_date"][0],
        "The balance date field must be a valid date."
    );
    response
        .assert_unprocessable()
        .assert_invalid(&["balances.2.balance_date", "balances.2.balance"]);

    Ok(())
}

#[laravel::test]
async fn a_null_invested_amount_clears_the_days_one(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Investment).await?;
    create!(AccountBalance {
        account_id: account.id,
        balance_date: date(2026, 1, 31),
        balance: 100,
        invested_amount: 50_i64
    })
    .await?;

    app.post(format!("/api/accounts/{}/balances", account.id))
        .acting_as(&user)
        .json(json!({ "balance_date": "2026-01-31", "balance": 200 }))
        .await
        .assert_created()
        .assert_json_path("data.invested_amount", 50);

    app.post(format!("/api/accounts/{}/balances", account.id))
        .acting_as(&user)
        .json(json!({ "balance_date": "2026-01-31", "balance": 300, "invested_amount": null }))
        .await
        .assert_created()
        .assert_json_path("data.invested_amount", serde_json::Value::Null);

    assert_eq!(balances_of(&account).await?[0].invested_amount, None);

    Ok(())
}

#[laravel::test]
async fn a_credit_card_refuses_bulk_balances(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let card = account_of(&user, AccountType::CreditCard).await?;

    app.post(format!("/api/accounts/{}/balances/bulk", card.id))
        .acting_as(&user)
        .json(json!({ "balances": [{ "balance_date": "2026-01-01", "balance": 1000 }] }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.balances.0", AccountType::NO_BALANCE_MESSAGE);

    Ok(())
}

#[laravel::test]
async fn a_deleted_accounts_balances_are_not_found(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    app.get(format!("/api/accounts/{}/balances", account.id))
        .acting_as(&user)
        .await
        .assert_not_found();
    app.post(format!("/api/accounts/{}/balances", account.id))
        .acting_as(&user)
        .json(json!({}))
        .await
        .assert_not_found();

    Ok(())
}

/// `App\Rules\StorableDate`: years PHP would silently truncate or MySQL refuses.
#[laravel::test]
async fn a_balance_date_in_a_year_nobody_means_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = account_of(&user, AccountType::Checking).await?;

    for day in [
        "262004-08-10",
        "20026-11-10",
        "262004/08/10",
        "0026-11-10",
        "1899-12-31",
    ] {
        app.post(format!("/api/accounts/{}/balances/bulk", account.id))
            .acting_as(&user)
            .json(json!({ "balances": [{ "balance_date": day, "balance": 1_000 }] }))
            .await
            .assert_unprocessable()
            .assert_invalid(&["balances.0.balance_date"]);
    }

    Ok(())
}
