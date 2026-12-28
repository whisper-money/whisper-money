//! `/api/v1/accounts`: what a write leaves in the database beyond its answer. The PHP suite
//! (`tests/Feature/Api/V1/AccountsTest.php` and `BalancesTest.php`) covers the rest against this
//! app.

use app::enums::{AccountType, StatementFrequency};
use app::models::{Account, AccountBalance, CreditCardDetail, LoanDetail, PersonalAccessToken, RealEstateDetail, User};
use laravel::model::create;
use laravel::str::Uuid;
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

// The message says the rest of the call was saved, which holds for the MCP tool that shares it but
// not here, where the edit is rolled back whole: a PHP bug the port keeps, reported on the PR.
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

#[laravel::test]
async fn a_new_loan_becomes_the_mortgage_of_the_property_it_names(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    create!(RealEstateDetail::factory() { account_id: property.id, linked_loan_account_id: None }).await?;

    let response = app
        .post("/api/v1/accounts")
        .header("authorization", &bearer)
        .json(json!({
            "name": "Mortgage", "type": "loan", "currency_code": "EUR", "balance": 15_000_000,
            "annual_interest_rate": 2.5, "loan_term_months": 360, "original_amount": 20_000_000,
            "linked_real_estate_account_id": property.id,
        }))
        .await;

    response.assert_status(201);
    let loan = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::r#type.eq(AccountType::Loan))
        .first()
        .await?
        .expect("the loan");
    let detail = RealEstateDetail::query()
        .filter(RealEstateDetail::account_id.eq(property.id))
        .first()
        .await?
        .expect("the property's detail");
    assert_eq!(detail.linked_loan_account_id, Some(loan.id));
    assert!(
        LoanDetail::query()
            .filter(LoanDetail::account_id.eq(loan.id))
            .exists()
            .await?
    );

    // Taken now, the property can't be the mortgage of a second loan.
    app.post("/api/v1/accounts")
        .header("authorization", &bearer)
        .json(json!({
            "name": "Second", "type": "loan", "currency_code": "EUR",
            "linked_real_estate_account_id": property.id,
        }))
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.linked_real_estate_account_id",
            json!(["The selected property is already linked to a loan."]),
        );

    Ok(())
}

#[laravel::test]
async fn a_connection_field_is_refused_once_with_where_connections_come_from(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;

    let response = app
        .post("/api/v1/accounts")
        .header("authorization", &bearer)
        .json(json!({
            "name": "Bank", "type": "checking", "currency_code": "EUR", "iban": "x",
            "banking_connection_id": "x",
        }))
        .await;

    response
        .assert_status(422)
        .assert_json_path("errors.iban", json!(["This endpoint does not take a iban field."]));
    let refusals = response.json()["errors"]["banking_connection_id"].clone();
    assert_eq!(refusals.as_array().map(Vec::len), Some(1));
    assert!(
        refusals[0]
            .as_str()
            .is_some_and(|message| message.starts_with("A bank-connected account cannot be created"))
    );
    assert!(!Account::query().filter(Account::user_id.eq(user.id)).exists().await?);

    Ok(())
}

/// A property's purchase date goes to MySQL as sent and its value is drawn from the day Carbon
/// reads; a loan's start date is the day Eloquent's cast reads. Both are refused in the future or
/// before 1900, as PHP compares them.
#[laravel::test]
async fn a_loan_start_date_the_database_refuses_fails_only_the_write(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-19T00:00:00Z".parse::<laravel::time::Timestamp>()?);
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;
    let path = format!("/api/v1/accounts/{}", loan.id);

    app.patch(&path)
        .header("authorization", &bearer)
        .json(json!({ "loan_start_date": "99991211 +1 month" }))
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.annual_interest_rate.0",
            json!("This account has no loan details yet, so annual_interest_rate, loan_term_months and original_amount are all needed to create them. The loan details were left alone; any other field in the same call was saved."),
        );
    app.patch(&path)
        .header("authorization", &bearer)
        .json(json!({
            "loan_start_date": "99991211 +1 month", "annual_interest_rate": 3.5, "loan_term_months": 240,
            "original_amount": 20_000_000,
        }))
        .await
        .assert_status(500);
    assert!(
        LoanDetail::query()
            .filter(LoanDetail::account_id.eq(loan.id))
            .first()
            .await?
            .is_none()
    );

    Ok(())
}

#[laravel::test]
async fn a_search_bound_past_year_9999_matches_nothing(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    create!(app::models::Transaction::factory() {
        user_id: user.id, account_id: account.id, transaction_date: date(2026, 12, 1),
    })
    .await?;
    let bearer = writer(&user).await?;

    for query in [
        "to=2030-01-01",
        "from=9999-12-03%20last%20day%20of%20next%20month&to=2030-01-01",
        "to=9999-12-03%20%2B2%20months",
    ] {
        let expected = usize::from(query == "to=2030-01-01");
        app.get(format!("/api/v1/transactions?{query}"))
            .header("authorization", &bearer)
            .await
            .assert_ok()
            .assert_json_count_at("data", expected);
    }

    Ok(())
}

#[laravel::test]
async fn a_property_value_is_drawn_from_the_moment_its_purchase_date_was_read_at(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-12-19T15:42:07Z".parse::<laravel::time::Timestamp>()?);
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;

    for (sent, on_april_first) in [
        ("2026-03-04", 15_965_517_i64),
        ("2026-03-04 10:00", 15_954_441),
        ("2026-03-04T23:30:00-05:00", 15_938_223),
    ] {
        let response = app
            .post("/api/v1/accounts")
            .header("authorization", &bearer)
            .json(json!({
                "name": "Flat", "type": "real_estate", "currency_code": "EUR", "property_type": "residential",
                "purchase_price": 15_000_000, "purchase_date": sent, "balance": 25_000_000,
            }))
            .await;
        response.assert_created();
        let id: Uuid = response.json()["data"]["id"].as_str().unwrap().parse()?;
        let balance = AccountBalance::query()
            .filter(AccountBalance::account_id.eq(id) & AccountBalance::balance_date.eq(date(2026, 4, 1)))
            .first()
            .await?
            .unwrap();

        assert_eq!(balance.balance, on_april_first, "{sent}");
    }

    Ok(())
}

#[laravel::test]
async fn detail_dates_are_parsed_loosely_but_written_as_sent(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-19T15:42:07Z".parse::<laravel::time::Timestamp>()?);
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    create!(RealEstateDetail::factory() { account_id: property.id }).await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;

    app.patch(format!("/api/v1/accounts/{}", property.id))
        .header("authorization", &bearer)
        .json(json!({ "purchase_date": "2020-09-10 10:00" }))
        .await
        .assert_ok();
    let detail = RealEstateDetail::query()
        .filter(RealEstateDetail::account_id.eq(property.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(detail.purchase_date, Some(date(2020, 9, 10)));

    // MySQL refuses this spelling, so PHP's write fails, but only once it writes: the stored
    // day's midnight is no change.
    for (sent, status) in [("10 September 2020", 200), ("11 September 2020", 500)] {
        app.patch(format!("/api/v1/accounts/{}", property.id))
            .header("authorization", &bearer)
            .json(json!({ "purchase_date": sent }))
            .await
            .assert_status(status);
    }
    for (sent, error) in [
        ("tomorrow", "The purchase date field must be a valid date."),
        (
            "2026-12-19 +1 day",
            "The purchase date field must be a date before or equal to today.",
        ),
        (
            "1899-12-31 23:59",
            "The purchase date field must be a date after or equal to 1900-01-01.",
        ),
    ] {
        app.patch(format!("/api/v1/accounts/{}", property.id))
            .header("authorization", &bearer)
            .json(json!({ "purchase_date": sent }))
            .await
            .assert_status(422)
            .assert_json_path("errors.purchase_date.0", json!(error));
    }

    app.patch(format!("/api/v1/accounts/{}", loan.id))
        .header("authorization", &bearer)
        .json(json!({
            "annual_interest_rate": 3.5, "loan_term_months": 240, "original_amount": 20_000_000,
            "loan_start_date": "first monday of march 2024",
        }))
        .await
        .assert_ok();
    let terms = LoanDetail::query()
        .filter(LoanDetail::account_id.eq(loan.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(terms.start_date, date(2024, 3, 4));

    Ok(())
}

/// An edit writes a property's purchase date or a loan's start date when Eloquent reads it as
/// another moment than the stored day's midnight, as PHP's dirty check does: a time on the same
/// day touches the row, and a midnight in another zone, which MySQL would store as the day
/// before, writes nothing.
#[laravel::test]
async fn a_detail_date_is_written_when_eloquent_reads_another_moment(app: Application) -> laravel::Result<()> {
    let start: laravel::time::Timestamp = "2026-12-19T15:42:07Z".parse()?;
    app.travel_to(start);
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    create!(RealEstateDetail::factory() { account_id: property.id, purchase_date: Some(date(2020, 9, 10)) }).await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;
    create!(LoanDetail::factory() { account_id: loan.id, start_date: date(2024, 3, 4) }).await?;

    let property_detail = || async {
        let detail = RealEstateDetail::query()
            .filter(RealEstateDetail::account_id.eq(property.id))
            .first()
            .await?
            .unwrap();
        Ok::<_, laravel::Error>((detail.purchase_date, detail.updated_at))
    };
    let loan_detail = || async {
        let detail = LoanDetail::query()
            .filter(LoanDetail::account_id.eq(loan.id))
            .first()
            .await?
            .unwrap();
        Ok::<_, laravel::Error>((detail.start_date, detail.updated_at))
    };
    let mut hour = 0;
    let mut patch = async |id: Uuid, body: serde_json::Value| {
        hour += 1;
        app.travel_to(start + laravel::time::SignedDuration::from_hours(hour));
        app.patch(format!("/api/v1/accounts/{id}"))
            .header("authorization", &bearer)
            .json(body)
            .await
            .assert_ok();
        laravel::now().timestamp()
    };

    patch(property.id, json!({ "purchase_date": "2020-09-10" })).await;
    patch(property.id, json!({ "purchase_date": "2020-09-10T00:00:00+05:00" })).await;
    assert_eq!(property_detail().await?, (Some(date(2020, 9, 10)), Some(start)));
    let touched = patch(property.id, json!({ "purchase_date": "2020-09-10 10:00" })).await;
    assert_eq!(property_detail().await?, (Some(date(2020, 9, 10)), Some(touched)));

    patch(loan.id, json!({ "loan_start_date": "2024-03-04T00:00:00+05:00" })).await;
    assert_eq!(loan_detail().await?, (date(2024, 3, 4), Some(start)));
    let touched = patch(loan.id, json!({ "loan_start_date": "2024-03-04 08:00" })).await;
    assert_eq!(loan_detail().await?, (date(2024, 3, 4), Some(touched)));

    Ok(())
}

/// A balance's day goes to MySQL as sent, as PHP's does: MySQL finds the day's row by comparing
/// the column with it, so another spelling of the day replaces the snapshot, and a new one answers
/// with the day Eloquent's cast reads.
#[laravel::test]
async fn a_balance_day_is_matched_and_stored_as_mysql_reads_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bearer = writer(&user).await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let path = format!("/api/v1/accounts/{}/balances", account.id);
    let record = |day: &str, balance: i64| {
        app.post(&path)
            .header("authorization", &bearer)
            .json(json!({ "balance": balance, "balance_date": day }))
    };

    record("2026-03-04 10:00", 100)
        .await
        .assert_created()
        .assert_json_path("data.balance_date", json!("2026-03-04"));
    record("20260304", 200)
        .await
        .assert_ok()
        .assert_json_path("data.balance", json!(200));
    record("2026-03-04 tomorrow", 300)
        .await
        .assert_ok()
        .assert_json_path("data.balance_date", json!("2026-03-04"));
    record("20260306", 400)
        .await
        .assert_created()
        .assert_json_path("data.balance_date", json!("1970-08-23"));
    record("2026-03-07 tomorrow", 500).await.assert_status(500);

    let days: Vec<_> = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .get()
        .await?
        .into_iter()
        .map(|row| (row.balance_date, row.balance))
        .collect();
    assert_eq!(days.len(), 2);
    assert!(days.contains(&(date(2026, 3, 4), 300)));
    assert!(days.contains(&(date(2026, 3, 6), 400)));

    Ok(())
}
