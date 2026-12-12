//! `/api/v1/accounts`: what a write leaves in the database beyond its answer. The PHP suite
//! (`tests/Feature/Api/V1/AccountsTest.php` and `BalancesTest.php`) covers the rest against this
//! app.

use app::enums::{AccountType, StatementFrequency};
use app::models::{Account, CreditCardDetail, LoanDetail, PersonalAccessToken, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use serde_json::json;

async fn writer(user: &User) -> laravel::Result<String> {
    let abilities = vec!["api:read".to_owned(), "api:write".to_owned()];
    let (_, plain) = PersonalAccessToken::issue(user, "api", abilities, None).await?;

    Ok(format!("Bearer {plain}"))
}

#[laravel::test]
async fn a_new_credit_card_keeps_its_statement_dates_and_limit(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;

    let response = app
        .post("/api/v1/accounts")
        .header("authorization", &bearer)
        .json(json!({
            "name": "Card", "type": "credit_card", "currency_code": "EUR",
            "statement_closing_date": "2026-01-05", "payment_due_date": "2026-01-12",
            "statement_frequency": "weekly", "credit_limit": 300_000,
        }))
        .await;

    response
        .assert_status(201)
        .assert_json_path("data.credit_card_detail.credit_limit", json!(300_000))
        .assert_json_path("data.credit_card_detail.statement_frequency", json!("weekly"));
    let account = Account::query()
        .filter(Account::user_id.eq(user.id))
        .first()
        .await?
        .expect("the account");
    let detail = CreditCardDetail::query()
        .filter(CreditCardDetail::account_id.eq(account.id))
        .first()
        .await?
        .expect("the card's detail");
    assert_eq!(detail.statement_closing_date, Some(date(2026, 1, 5)));
    assert_eq!(detail.payment_due_date, Some(date(2026, 1, 12)));
    assert_eq!(detail.statement_frequency, StatementFrequency::Weekly);

    Ok(())
}

#[laravel::test]
async fn a_due_date_past_the_cycle_is_refused_against_the_stored_frequency(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let account = create!(Account::factory().credit_card() { user_id: user.id }).await?;
    create!(CreditCardDetail::factory() {
        account_id: account.id,
        statement_frequency: StatementFrequency::Weekly,
    })
    .await?;

    app.patch(format!("/api/v1/accounts/{}", account.id))
        .header("authorization", &bearer)
        .json(json!({ "statement_closing_date": "2026-01-05", "payment_due_date": "2026-01-20" }))
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.payment_due_date",
            json!(["The payment due date must be within 7 days of the statement closing date."]),
        );

    Ok(())
}

#[laravel::test]
async fn a_partial_loan_rolls_back_the_rest_of_the_edit(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let account = create!(Account::factory().loan() { user_id: user.id, name: "Mortgage" }).await?;

    app.patch(format!("/api/v1/accounts/{}", account.id))
        .header("authorization", &bearer)
        .json(json!({ "name": "Renamed", "annual_interest_rate": 3.5 }))
        .await
        .assert_status(422)
        .assert_json_path(
            "message",
            json!("This account has no loan details yet, so annual_interest_rate, loan_term_months and original_amount are all needed to create them. The loan details were left alone; any other field in the same call was saved. (and 1 more error)"),
        );

    assert_eq!(Account::find_or_fail(account.id).await?.name, "Mortgage");
    assert!(
        !LoanDetail::query()
            .filter(LoanDetail::account_id.eq(account.id))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn a_type_without_a_ledger_is_refused_on_a_connected_account(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let account = create!(Account::factory().connected() { user_id: user.id, r#type: AccountType::Checking }).await?;

    let response = app
        .patch(format!("/api/v1/accounts/{}", account.id))
        .header("authorization", &bearer)
        .json(json!({ "type": "loan" }))
        .await;

    response.assert_status(422);
    assert!(
        response.json()["errors"]["type"][0]
            .as_str()
            .is_some_and(|message| message.contains("A balance-only type like loan"))
    );
    assert_eq!(Account::find_or_fail(account.id).await?.r#type, AccountType::Checking);

    Ok(())
}
