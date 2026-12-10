//! `App\Http\Controllers\Settings\AccountController` and `App\Services\AccountWriteService`,
//! ported from `tests/Feature/Settings/AccountTest.php`.

use app::enums::AccountType;
use app::models::concerns::SoftDeletes;
use app::models::{Account, AccountBalance, Bank, CreditCardDetail, Transaction, User};
use laravel::model::create;
use laravel::testing::prelude::*;

fn form<'a>(fields: &[(&'a str, &'a str)]) -> Vec<(&'a str, String)> {
    fields
        .iter()
        .map(|(name, value)| (*name, (*value).to_owned()))
        .collect()
}

async fn owned_account(user: &User, bank: &Bank) -> laravel::Result<Account> {
    create!(Account::factory().with_balance() { user_id: user.id, bank_id: bank.id, currency_code: "EUR" }).await
}

#[laravel::test]
async fn the_old_manage_accounts_page_moved_to_the_accounts_page_for_good(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/settings/accounts")
        .acting_as(&user)
        .await
        .assert_status(301)
        .assert_redirect_to("http://localhost/accounts");

    Ok(())
}

/// The old page's redirect answers `GET` only, so it never swallows the `POST` that creates an
/// account (#1481).
#[laravel::test]
async fn the_old_pages_redirect_leaves_account_creation_to_the_store_action(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/accounts")
        .acting_as(&user)
        .json(serde_json::json!({ "name": "Cash", "type": "others", "currency_code": "EUR" }))
        .await
        .assert_created();

    Ok(())
}

#[laravel::test]
async fn an_account_is_created_with_its_opening_balance_on_the_owners_day(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bank = Bank::factory().create().await?;
    let bank_id = bank.id.to_string();

    app.post("/settings/accounts")
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(form(&[
            ("name", "My Savings Account"),
            ("bank_id", &bank_id),
            ("currency_code", "EUR"),
            ("type", "savings"),
            ("balance", "150000"),
        ]))
        .await
        .assert_redirect_to("http://localhost/accounts");

    let account = Account::first_where(Account::user_id.eq(user.id))
        .await?
        .expect("the account");
    assert_eq!(account.bank_id, Some(bank.id));
    assert_eq!(account.r#type, AccountType::Savings);
    let balance = AccountBalance::first_where(AccountBalance::account_id.eq(account.id))
        .await?
        .expect("a balance");
    assert_eq!(balance.balance, 150_000);
    assert_eq!(balance.balance_date, user.local_today());
    assert_eq!(balance.invested_amount, None);

    let user = User::find(user.id).await?.expect("the user");
    assert_eq!(user.currency_code, "EUR");

    Ok(())
}

#[laravel::test]
async fn the_onboarding_form_gets_the_new_account_as_json(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let response = app
        .post("/settings/accounts")
        .acting_as(&user)
        .json(serde_json::json!({ "name": "Main account", "type": "checking", "currency_code": "EUR", "balance": 250000 }))
        .await;
    response.assert_created().assert_json_path("name", "Main account");

    let id = response.json()["id"].as_str().expect("an id").to_owned();
    let account = Account::first_where(Account::user_id.eq(user.id))
        .await?
        .expect("the account");
    assert_eq!(account.id.to_string(), id);
    assert_eq!(account.bank_id, None);

    Ok(())
}

#[laravel::test]
async fn an_investment_opens_at_its_invested_amount_when_that_is_all_there_is(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/accounts")
        .acting_as(&user)
        .form(form(&[
            ("name", "My Pension Plan"),
            ("currency_code", "USD"),
            ("type", "retirement"),
            ("invested_amount", "120000"),
        ]))
        .await
        .assert_redirect();

    let account = Account::first_where(Account::user_id.eq(user.id))
        .await?
        .expect("the account");
    let balance = AccountBalance::first_where(AccountBalance::account_id.eq(account.id))
        .await?
        .expect("a balance");
    assert_eq!((balance.balance, balance.invested_amount), (120_000, Some(120_000)));

    Ok(())
}

#[laravel::test]
async fn a_credit_card_opens_with_its_limit_and_no_balance(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/accounts")
        .acting_as(&user)
        .form(form(&[
            ("name", "Visa"),
            ("currency_code", "USD"),
            ("type", "credit_card"),
            ("balance", "150000"),
            ("credit_limit", "300000"),
        ]))
        .await
        .assert_redirect();

    let account = Account::first_where(Account::user_id.eq(user.id))
        .await?
        .expect("the account");
    assert!(
        AccountBalance::first_where(AccountBalance::account_id.eq(account.id))
            .await?
            .is_none()
    );
    let detail = CreditCardDetail::first_where(CreditCardDetail::account_id.eq(account.id))
        .await?
        .expect("a detail");
    assert_eq!(detail.credit_limit, Some(300_000));

    Ok(())
}

#[laravel::test]
async fn a_new_account_is_refused_what_the_php_form_refuses(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/accounts")
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(form(&[]))
        .await
        .assert_redirect_back_with_errors(&["name", "currency_code", "type"]);

    // A first account sets the user's own currency, which can't be bitcoin.
    app.post("/settings/accounts")
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(form(&[
            ("name", "Bitcoin"),
            ("currency_code", "BTC"),
            ("type", "investment"),
        ]))
        .await
        .assert_redirect_back_with_errors(&["currency_code"]);

    app.post("/settings/accounts")
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(form(&[
            ("name", "Savings"),
            ("currency_code", "USD"),
            ("type", "nonsense"),
            ("balance", "not-a-number"),
        ]))
        .await
        .assert_redirect_back_with_errors(&["type", "balance"]);

    Ok(())
}

#[laravel::test]
async fn an_account_is_updated_and_sent_back_to_the_page_it_came_from(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bank = Bank::factory().create().await?;
    let account = owned_account(&user, &bank).await?;

    app.patch(format!("/settings/accounts/{}", account.id))
        .acting_as(&user)
        .from("http://elsewhere.test/accounts/1")
        .form(form(&[
            ("name", "Joint"),
            ("bank_id", ""),
            ("currency_code", "USD"),
            ("type", "others"),
            ("ownership_percentage", "50"),
            ("ownership_applies_to_balance", "1"),
        ]))
        .await
        .assert_redirect_to("http://elsewhere.test/accounts/1");

    let account = Account::find(account.id).await?.expect("the account");
    assert_eq!(account.name, "Joint");
    assert_eq!(account.bank_id, None);
    assert_eq!(account.currency_code, "USD");
    assert_eq!(account.r#type, AccountType::Others);
    assert_eq!(account.ownership_percentage, 50);
    assert!(account.ownership_applies_to_balance);

    Ok(())
}

#[laravel::test]
async fn another_users_account_is_neither_updated_nor_deleted(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bank = Bank::factory().create().await?;
    let account = owned_account(&User::factory().create().await?, &bank).await?;
    let bank_id = bank.id.to_string();

    app.patch(format!("/settings/accounts/{}", account.id))
        .acting_as(&user)
        .form(form(&[
            ("name", "hacked"),
            ("bank_id", &bank_id),
            ("currency_code", "USD"),
            ("type", "checking"),
        ]))
        .await
        .assert_forbidden();

    app.delete(format!("/settings/accounts/{}", account.id))
        .acting_as(&user)
        .await
        .assert_forbidden();

    assert!(!Account::find(account.id).await?.expect("the account").is_deleted());

    Ok(())
}

#[laravel::test]
async fn a_connected_account_keeps_its_bank_and_currency(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bank = Bank::factory().create().await?;
    let account = create!(Account::factory().connected() {
        user_id: user.id,
        bank_id: bank.id,
        currency_code: "EUR",
        r#type: AccountType::Checking,
    })
    .await?;
    let url = format!("/settings/accounts/{}", account.id);
    let bank_id = bank.id.to_string();
    let other_bank = Bank::factory().create().await?.id.to_string();

    for (bank_id, currency_code, field) in [
        (other_bank.as_str(), "EUR", "bank_id"),
        ("", "EUR", "bank_id"),
        (bank_id.as_str(), "USD", "currency_code"),
    ] {
        app.patch(&url)
            .acting_as(&user)
            .from("http://localhost/accounts")
            .form(form(&[
                ("name", "Renamed"),
                ("bank_id", bank_id),
                ("currency_code", currency_code),
                ("type", "checking"),
            ]))
            .await
            .assert_redirect_back_with_errors(&[field]);
    }

    app.patch(&url)
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(form(&[
            ("name", "Renamed"),
            ("currency_code", "EUR"),
            ("type", "checking"),
        ]))
        .await
        .assert_redirect_back_with_errors(&["bank_id"]);

    app.patch(&url)
        .acting_as(&user)
        .form(form(&[
            ("name", "Renamed"),
            ("bank_id", &bank_id),
            ("currency_code", "EUR"),
            ("type", "checking"),
        ]))
        .await
        .assert_redirect();
    assert_eq!(Account::find(account.id).await?.expect("the account").name, "Renamed");

    Ok(())
}

#[laravel::test]
async fn deleting_an_account_soft_deletes_it_with_its_transactions(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bank = Bank::factory().create().await?;
    let account = owned_account(&user, &bank).await?;
    let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;

    app.delete(format!("/settings/accounts/{}", account.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("http://localhost/accounts");

    assert!(Account::find(account.id).await?.expect("the account").is_deleted());
    assert!(
        Transaction::find(transaction.id)
            .await?
            .expect("the transaction")
            .is_deleted()
    );

    // Already gone: route model binding leaves trashed rows out.
    app.delete(format!("/settings/accounts/{}", account.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_connected_account_has_to_be_archived_before_it_is_deleted(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory().connected() { user_id: user.id }).await?;

    app.delete(format!("/settings/accounts/{}", account.id))
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_forbidden()
        .assert_json_path(
            "message",
            "Archive this account first: it is still connected to your bank.",
        );

    assert!(!Account::find(account.id).await?.expect("the account").is_deleted());

    Ok(())
}
