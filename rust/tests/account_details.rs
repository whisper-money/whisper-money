//! `RealEstateDetailController`, `LoanDetailController` and `CreditCardDetailController`, ported
//! from `tests/Feature/RealEstateTest.php`, `LoanTest.php` and `CreditCardStatementTest.php`.

use app::enums::{AccountType, PropertyType, StatementFrequency};
use app::jobs::GenerateHistoricalLoanBalancesJob;
use app::models::{Account, AccountBalance, CreditCardDetail, LoanDetail, RealEstateDetail, User};
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::json;

async fn onboarded_user() -> laravel::Result<User> {
    User::factory().onboarded().create().await
}

fn show_url(account: &Account) -> String {
    format!("http://localhost/accounts/{}", account.id)
}

async fn card_of(user: &User) -> laravel::Result<(Account, CreditCardDetail)> {
    let card = create!(Account::factory().credit_card() { user_id: user.id }).await?;
    let detail = create!(CreditCardDetail::factory() {
        account_id: card.id,
        statement_closing_date: date(2026, 3, 5),
        payment_due_date: date(2026, 3, 20),
    })
    .await?;

    Ok((card, detail))
}

async fn fresh_card_detail(card: &Account) -> laravel::Result<Option<CreditCardDetail>> {
    CreditCardDetail::first_where(CreditCardDetail::account_id.eq(card.id)).await
}

#[laravel::test]
async fn a_property_detail_takes_what_is_sent_and_clears_what_is_null(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    let detail = create!(RealEstateDetail::factory().with_linked_loan(&loan) {
        account_id: property.id,
        property_type: PropertyType::Residential,
        address: "Old Address",
    })
    .await?;

    app.patch(format!("/accounts/{}/real-estate-detail", property.id))
        .acting_as(&user)
        .json(json!({
            "property_type": "commercial",
            "address": "New Address",
            "purchase_price": 50_000_000,
            "revaluation_percentage": 5.25,
            "linked_loan_account_id": null,
        }))
        .await
        .assert_redirect_to(show_url(&property));

    let detail = RealEstateDetail::find(detail.id).await?.expect("the detail");
    assert_eq!(detail.property_type, PropertyType::Commercial);
    assert_eq!(detail.address.as_deref(), Some("New Address"));
    assert_eq!(detail.purchase_price, Some(50_000_000));
    assert_eq!(
        detail.revaluation_percentage.map(|value| value.to_string()),
        Some("5.25".to_owned())
    );
    assert_eq!(detail.linked_loan_account_id, None);

    Ok(())
}

#[laravel::test]
async fn a_property_detail_is_only_edited_by_its_owner_and_only_when_it_exists(
    app: Application,
) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let without_detail = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    let others = RealEstateDetail::factory().create().await?;
    let others_loan = Account::factory().loan().create().await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    create!(RealEstateDetail::factory() { account_id: property.id }).await?;

    app.patch(format!("/accounts/{}/real-estate-detail", without_detail.id))
        .acting_as(&user)
        .json(json!({ "property_type": "commercial" }))
        .await
        .assert_not_found();
    app.patch(format!("/accounts/{}/real-estate-detail", others.account_id))
        .acting_as(&user)
        .json(json!({ "address": "Hacked Address" }))
        .await
        .assert_forbidden();
    app.patch(format!("/accounts/{}/real-estate-detail", property.id))
        .acting_as(&user)
        .json(json!({ "linked_loan_account_id": others_loan.id, "revaluation_percentage": 150 }))
        .await
        .assert_invalid(&["linked_loan_account_id", "revaluation_percentage"]);

    Ok(())
}

#[laravel::test]
async fn a_loans_terms_are_updated_and_the_form_goes_back_where_it_came_from(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;
    let detail = create!(LoanDetail::factory() { account_id: loan.id, loan_term_months: 360_i32 }).await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;

    app.patch(format!("/accounts/{}/loan-detail", loan.id))
        .acting_as(&user)
        .from(&show_url(&property))
        .json(json!({ "annual_interest_rate": 100, "loan_term_months": 300 }))
        .await
        .assert_redirect_to(show_url(&property));

    let detail = LoanDetail::find(detail.id).await?.expect("the detail");
    assert_eq!(detail.annual_interest_rate.to_string(), "100.000");
    assert_eq!(detail.loan_term_months, 300);

    app.patch(format!("/accounts/{}/loan-detail", loan.id))
        .acting_as(&user)
        .json(json!({ "annual_interest_rate": 200, "loan_term_months": -5 }))
        .await
        .assert_invalid(&["annual_interest_rate", "loan_term_months"]);

    Ok(())
}

#[laravel::test]
async fn a_loan_without_terms_needs_all_of_them(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;

    app.patch(format!("/accounts/{}/loan-detail", loan.id))
        .acting_as(&user)
        .json(json!({ "start_date": "2024-01-01" }))
        .await
        .assert_redirect_to(show_url(&loan))
        .assert_invalid(&["annual_interest_rate", "loan_term_months", "original_amount"]);

    assert!(
        LoanDetail::first_where(LoanDetail::account_id.eq(loan.id))
            .await?
            .is_none()
    );

    Ok(())
}

#[laravel::test]
async fn new_loan_terms_draw_the_balance_history_and_queue_the_older_part(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    app.travel_to("2026-03-15T12:00:00Z".parse::<Timestamp>()?);
    let user = onboarded_user().await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;
    create!(AccountBalance {
        account_id: loan.id,
        balance_date: date(2026, 3, 15),
        balance: 15_000_000_i64
    })
    .await?;

    app.patch(format!("/accounts/{}/loan-detail", loan.id))
        .acting_as(&user)
        .json(json!({
            "annual_interest_rate": 3.5,
            "loan_term_months": 360,
            "start_date": "2022-03-15",
            "original_amount": 20_000_000,
        }))
        .await
        .assert_redirect();

    let balances = AccountBalance::query()
        .filter(AccountBalance::account_id.eq(loan.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await?;
    assert_eq!(
        balances.first().map(|balance| balance.balance_date),
        Some(date(2025, 3, 1))
    );
    assert_eq!(balances.len(), 14);
    assert_eq!(balances.last().map(|balance| balance.balance), Some(15_000_000));
    queue.assert_pushed_where::<GenerateHistoricalLoanBalancesJob>(|job| {
        job.start_date == date(2022, 3, 15) && job.from == date(2022, 3, 15) && job.to == date(2025, 2, 28)
    });

    Ok(())
}

#[laravel::test]
async fn another_users_loan_is_refused(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let others = LoanDetail::factory().create().await?;

    app.patch(format!("/accounts/{}/loan-detail", others.account_id))
        .acting_as(&user)
        .json(json!({ "annual_interest_rate": 1.0 }))
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn a_cards_statement_dates_and_limit_are_saved(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let (card, _) = card_of(&user).await?;

    app.patch(format!("/accounts/{}/credit-card-detail", card.id))
        .acting_as(&user)
        .json(json!({
            "statement_closing_date": "2026-04-01",
            "payment_due_date": "2026-04-08",
            "statement_frequency": "weekly",
        }))
        .await
        .assert_redirect_to(show_url(&card));
    app.patch(format!("/accounts/{}/credit-card-detail", card.id))
        .acting_as(&user)
        .json(json!({ "credit_limit": 150_000, "statement_frequency": null }))
        .await
        .assert_valid(&[]);

    let detail = fresh_card_detail(&card).await?.expect("the detail");
    assert_eq!(detail.statement_closing_date, Some(date(2026, 4, 1)));
    assert_eq!(detail.payment_due_date, Some(date(2026, 4, 8)));
    assert_eq!(detail.statement_frequency, StatementFrequency::Weekly);
    assert_eq!(detail.credit_limit, Some(150_000));

    Ok(())
}

#[laravel::test]
async fn clearing_a_cards_dates_keeps_its_limit_until_nothing_is_left(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let (card, mut detail) = card_of(&user).await?;
    laravel::model::update!(detail {
        credit_limit: Some(50_000_i64)
    })
    .await?;

    app.delete(format!("/accounts/{}/credit-card-detail", card.id))
        .acting_as(&user)
        .await
        .assert_redirect_to(show_url(&card));
    let detail = fresh_card_detail(&card).await?.expect("the detail");
    assert_eq!(detail.statement_closing_date, None);
    assert_eq!(detail.credit_limit, Some(50_000));

    app.patch(format!("/accounts/{}/credit-card-detail", card.id))
        .acting_as(&user)
        .json(json!({ "credit_limit": null }))
        .await
        .assert_valid(&[]);
    assert!(fresh_card_detail(&card).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn statement_dates_that_make_no_sense_are_refused(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let (card, detail) = card_of(&user).await?;
    let cases = [
        (json!({ "payment_due_date": "2026-05-10" }), "statement_closing_date"),
        (json!({ "statement_closing_date": "2026-04-25" }), "payment_due_date"),
        (
            json!({ "statement_closing_date": "soon", "payment_due_date": "2026-05-10" }),
            "statement_closing_date",
        ),
        (
            json!({ "statement_closing_date": "2026-04-25", "payment_due_date": "2026-04-20" }),
            "payment_due_date",
        ),
        (
            json!({ "statement_closing_date": "2026-04-01", "payment_due_date": "2026-05-17" }),
            "payment_due_date",
        ),
        (json!({ "statement_frequency": "biweekly" }), "statement_frequency"),
        // The stored statement is charged 15 days after it closes, too late for a weekly card.
        (json!({ "statement_frequency": "weekly" }), "statement_frequency"),
        (json!({ "credit_limit": 0 }), "credit_limit"),
    ];

    for (payload, field) in cases {
        app.patch(format!("/accounts/{}/credit-card-detail", card.id))
            .acting_as(&user)
            .json(payload)
            .await
            .assert_invalid(&[field]);
    }

    app.patch(format!("/accounts/{}/credit-card-detail", card.id))
        .acting_as(&user)
        .json(json!({ "statement_closing_date": "2026-04-25", "payment_due_date": "2026-04-20" }))
        .await
        .assert_invalid_messages(&[("payment_due_date", "can't be before the statement closing date")]);
    app.patch(format!("/accounts/{}/credit-card-detail", card.id))
        .acting_as(&user)
        .json(json!({ "statement_closing_date": "2026-04-01", "payment_due_date": "2026-05-16" }))
        .await
        .assert_valid(&[]);
    assert_eq!(
        CreditCardDetail::find(detail.id)
            .await?
            .and_then(|detail| detail.payment_due_date),
        Some(date(2026, 5, 16))
    );

    Ok(())
}

#[laravel::test]
async fn a_cards_detail_is_only_its_owners_and_only_on_a_card(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let intruder = onboarded_user().await?;
    let (card, _) = card_of(&user).await?;
    let checking = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;

    app.patch(format!("/accounts/{}/credit-card-detail", card.id))
        .acting_as(&intruder)
        .json(json!({ "statement_frequency": "weekly" }))
        .await
        .assert_forbidden();
    app.delete(format!("/accounts/{}/credit-card-detail", card.id))
        .acting_as(&intruder)
        .await
        .assert_forbidden();
    app.patch(format!("/accounts/{}/credit-card-detail", checking.id))
        .acting_as(&user)
        .json(json!({ "statement_closing_date": "2026-04-25", "payment_due_date": "2026-05-10" }))
        .await
        .assert_not_found();

    assert!(fresh_card_detail(&checking).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn the_edit_dialogs_payloads_are_taken_as_sent(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    let detail = create!(RealEstateDetail::factory() { account_id: property.id }).await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;
    let terms = create!(LoanDetail::factory() { account_id: loan.id }).await?;

    app.patch(format!("/accounts/{}/real-estate-detail", property.id))
        .acting_as(&user)
        .json(json!({
            "property_type": "residential",
            "address": null,
            "purchase_price": 25_000_000,
            "purchase_date": "2020-05-01",
            "area_value": "120.5",
            "area_unit": "",
            "notes": null,
            "revaluation_percentage": "3",
        }))
        .await
        .assert_redirect_to(show_url(&property));
    app.patch(format!("/accounts/{}/loan-detail", loan.id))
        .acting_as(&user)
        .from(&show_url(&loan))
        .json(json!({
            "annual_interest_rate": "3.5",
            "loan_term_months": "240",
            "start_date": "2020-01-15",
            "original_amount": 15_000_000,
        }))
        .await
        .assert_redirect_back_without_errors();
    app.patch(format!("/accounts/{}/loan-detail", loan.id))
        .acting_as(&user)
        .from(&show_url(&loan))
        .json(json!({}))
        .await
        .assert_redirect_back_without_errors();

    let detail = RealEstateDetail::find(detail.id).await?.expect("the detail");
    assert_eq!(
        detail.area_value.map(|value| value.to_string()),
        Some("120.50".to_owned())
    );
    assert_eq!(detail.area_unit, None);
    let terms = LoanDetail::find(terms.id).await?.expect("the terms");
    assert_eq!(terms.loan_term_months, 240);
    assert_eq!(terms.annual_interest_rate.to_string(), "3.500");

    Ok(())
}
