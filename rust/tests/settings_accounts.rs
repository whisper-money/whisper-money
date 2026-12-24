//! `App\Http\Controllers\Settings\AccountController` and `App\Services\AccountWriteService`,
//! ported from `tests/Feature/Settings/AccountTest.php`, and the real estate and loan accounts of
//! `RealEstateTest.php` and `LoanTest.php`.

use std::sync::atomic::{AtomicBool, Ordering};

use app::enums::{AccountType, PropertyType};
use app::jobs::{GenerateHistoricalLoanBalancesJob, GenerateHistoricalRealEstateBalancesJob};
use app::models::concerns::SoftDeletes;
use app::models::{Account, AccountBalance, Bank, CreditCardDetail, LoanDetail, RealEstateDetail, Transaction, User};
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;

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

async fn balances_of(account: &Account) -> laravel::Result<Vec<AccountBalance>> {
    AccountBalance::query()
        .filter(AccountBalance::account_id.eq(account.id))
        .order_by(AccountBalance::balance_date)
        .get()
        .await
}

#[laravel::test]
async fn a_property_is_created_with_its_detail_and_a_year_of_value_history(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    app.travel_to("2026-03-15T12:00:00Z".parse::<Timestamp>()?);
    let user = User::factory().create().await?;

    app.post("/settings/accounts")
        .acting_as(&user)
        .form(form(&[
            ("name", "Old Property"),
            ("currency_code", "EUR"),
            ("type", "real_estate"),
            ("property_type", "residential"),
            ("purchase_price", "10000000"),
            ("purchase_date", "2020-06-15"),
            ("revaluation_percentage", "2.5"),
            ("notes", ""),
            ("balance", "18000000"),
        ]))
        .await
        .assert_redirect();

    let account = Account::first_where(Account::user_id.eq(user.id))
        .await?
        .expect("the account");
    let detail = RealEstateDetail::first_where(RealEstateDetail::account_id.eq(account.id))
        .await?
        .expect("the detail");
    assert_eq!(detail.property_type, PropertyType::Residential);
    assert_eq!(detail.purchase_date, Some(date(2020, 6, 15)));
    assert_eq!(detail.notes, None);
    let balances = balances_of(&account).await?;
    assert_eq!(
        balances.first().map(|balance| balance.balance_date),
        Some(date(2025, 3, 1))
    );
    assert_eq!(
        balances.last().map(|balance| (balance.balance_date, balance.balance)),
        Some((date(2026, 3, 15), 18_000_000))
    );
    queue.assert_pushed_where::<GenerateHistoricalRealEstateBalancesJob>(|job| {
        job.purchase_date == date(2020, 6, 15) && job.purchase_price == 10_000_000 && job.current_value == 18_000_000
    });

    Ok(())
}

#[laravel::test]
async fn a_property_is_refused_without_its_type_or_with_an_ancient_purchase(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/settings/accounts")
        .acting_as(&user)
        .form(form(&[
            ("name", "House"),
            ("currency_code", "EUR"),
            ("type", "real_estate"),
        ]))
        .await
        .assert_invalid(&["property_type"]);
    app.post("/settings/accounts")
        .acting_as(&user)
        .form(form(&[
            ("name", "House"),
            ("currency_code", "EUR"),
            ("type", "real_estate"),
            ("property_type", "residential"),
            ("purchase_date", "1899-12-31"),
            ("revaluation_percentage", "150"),
        ]))
        .await
        .assert_invalid(&["purchase_date", "revaluation_percentage"]);

    assert!(Account::first_where(Account::user_id.eq(user.id)).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_loan_is_created_with_its_terms_its_history_and_its_property(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().create().await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    create!(RealEstateDetail::factory() { account_id: property.id }).await?;
    let start = laravel::time::today().saturating_sub(laravel::time::ToSpan::years(3));

    app.post("/settings/accounts")
        .acting_as(&user)
        .form(form(&[
            ("name", "Mortgage"),
            ("currency_code", "EUR"),
            ("type", "loan"),
            ("annual_interest_rate", "3.5"),
            ("loan_term_months", "360"),
            ("loan_start_date", &start.to_string()),
            ("original_amount", "20000000"),
            ("balance", "15000000"),
            ("linked_real_estate_account_id", &property.id.to_string()),
        ]))
        .await
        .assert_redirect();

    let loan = Account::first_where(Account::user_id.eq(user.id) & Account::r#type.eq(AccountType::Loan))
        .await?
        .expect("the loan");
    let detail = LoanDetail::first_where(LoanDetail::account_id.eq(loan.id))
        .await?
        .expect("the detail");
    assert_eq!(detail.annual_interest_rate.to_string(), "3.500");
    assert_eq!(detail.start_date, start);
    assert!(balances_of(&loan).await?.len() > 1);
    queue.assert_pushed::<GenerateHistoricalLoanBalancesJob>();
    let linked = RealEstateDetail::first_where(RealEstateDetail::account_id.eq(property.id)).await?;
    assert_eq!(linked.and_then(|detail| detail.linked_loan_account_id), Some(loan.id));

    Ok(())
}

#[laravel::test]
async fn a_new_loan_takes_its_terms_all_together_and_a_free_property_of_the_user(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let taken = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    let other_loan = create!(Account::factory().loan() { user_id: user.id }).await?;
    create!(RealEstateDetail::factory().with_linked_loan(&other_loan) { account_id: taken.id }).await?;

    app.post("/settings/accounts")
        .acting_as(&user)
        .form(form(&[
            ("name", "Loan"),
            ("currency_code", "EUR"),
            ("type", "loan"),
            ("loan_term_months", "360"),
            ("linked_real_estate_account_id", &taken.id.to_string()),
        ]))
        .await
        .assert_invalid_messages(&[
            ("annual_interest_rate", "required"),
            ("original_amount", "required"),
            ("linked_real_estate_account_id", "already linked to a loan"),
        ]);

    Ok(())
}

#[laravel::test]
async fn editing_a_loan_without_terms_reports_the_ones_missing(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bank = Bank::factory().create().await?;
    let loan = create!(Account::factory().loan() { user_id: user.id, bank_id: bank.id }).await?;
    let bank_id = bank.id.to_string();
    let edit = |name: &'static str, extra: &[(&'static str, &'static str)]| {
        let mut fields = form(&[
            ("name", name),
            ("bank_id", &bank_id),
            ("currency_code", "EUR"),
            ("type", "loan"),
        ]);
        fields.extend(form(extra));
        fields
    };

    app.patch(format!("/settings/accounts/{}", loan.id))
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(edit("Renamed", &[("loan_start_date", "2011-09-23")]))
        .await
        .assert_redirect_back_with_errors(&["annual_interest_rate", "loan_term_months", "original_amount"]);
    assert_eq!(
        Account::find(loan.id).await?.map(|loan| loan.name),
        Some("Renamed".to_owned())
    );
    assert!(
        LoanDetail::first_where(LoanDetail::account_id.eq(loan.id))
            .await?
            .is_none()
    );

    app.patch(format!("/settings/accounts/{}", loan.id))
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(edit(
            "Renamed",
            &[
                ("annual_interest_rate", "3.5"),
                ("loan_term_months", "360"),
                ("original_amount", "200000"),
            ],
        ))
        .await
        .assert_redirect_back_without_errors();
    let detail = LoanDetail::first_where(LoanDetail::account_id.eq(loan.id))
        .await?
        .expect("the detail");
    assert_eq!(detail.start_date, laravel::time::today());

    app.patch(format!("/settings/accounts/{}", loan.id))
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(edit("Renamed", &[("loan_start_date", "2011-09-23")]))
        .await
        .assert_redirect_back_without_errors();
    let detail = LoanDetail::find(detail.id).await?.expect("the detail");
    assert_eq!((detail.start_date, detail.loan_term_months), (date(2011, 9, 23), 360));

    Ok(())
}

#[laravel::test]
async fn editing_a_property_creates_its_detail_and_never_clears_a_field(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    let edit = |address: &'static str| {
        form(&[
            ("name", "Property"),
            ("currency_code", "EUR"),
            ("type", "real_estate"),
            ("property_type", "land"),
            ("address", address),
            ("revaluation_percentage", "1.50"),
        ])
    };

    app.patch(format!("/settings/accounts/{}", property.id))
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(edit("Main Street"))
        .await
        .assert_redirect_back_without_errors();
    app.patch(format!("/settings/accounts/{}", property.id))
        .acting_as(&user)
        .from("http://localhost/accounts")
        .form(edit(""))
        .await
        .assert_redirect_back_without_errors();

    let detail = RealEstateDetail::first_where(RealEstateDetail::account_id.eq(property.id))
        .await?
        .expect("the detail");
    assert_eq!(detail.property_type, PropertyType::Land);
    assert_eq!(detail.address.as_deref(), Some("Main Street"));
    assert_eq!(
        detail.revaluation_percentage.map(|value| value.to_string()),
        Some("1.50".to_owned())
    );

    Ok(())
}

#[laravel::test]
async fn the_create_dialogs_payloads_are_taken_as_sent(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let user = User::factory().create().await?;

    app.post("/settings/accounts")
        .acting_as(&user)
        .json(serde_json::json!({
            "name": "Flat",
            "type": "real_estate",
            "currency_code": "EUR",
            "balance": 30_000_000,
            "property_type": "residential",
            "address": null,
            "purchase_price": 25_000_000,
            "purchase_date": "2020-05-01",
            "area_value": "80",
            "area_unit": "",
            "linked_loan_account_id": null,
            "notes": null,
            "revaluation_percentage": "2.5",
        }))
        .await
        .assert_created();
    app.post("/settings/accounts")
        .acting_as(&user)
        .json(serde_json::json!({
            "name": "Mortgage",
            "type": "loan",
            "currency_code": "EUR",
            "balance": 15_000_000,
            "annual_interest_rate": "3.5",
            "loan_term_months": "360",
            "loan_start_date": "2020-01-15",
            "original_amount": 20_000_000,
            "linked_real_estate_account_id": null,
        }))
        .await
        .assert_created();

    let property = Account::first_where(Account::user_id.eq(user.id) & Account::r#type.eq(AccountType::RealEstate))
        .await?
        .expect("the property");
    let detail = RealEstateDetail::first_where(RealEstateDetail::account_id.eq(property.id))
        .await?
        .expect("its detail");
    assert_eq!(detail.area_unit, None);
    let loan = Account::first_where(Account::user_id.eq(user.id) & Account::r#type.eq(AccountType::Loan))
        .await?
        .expect("the loan");
    let terms = LoanDetail::first_where(LoanDetail::account_id.eq(loan.id))
        .await?
        .expect("its terms");
    assert_eq!(terms.loan_term_months, 360);

    Ok(())
}

/// Creates a loan three years old, whose history before the last twelve months is left to a job.
async fn create_old_loan(app: &Application, user: &User, bank: &Bank) -> laravel::testing::TestResponse {
    let start = laravel::time::today().saturating_sub(laravel::time::ToSpan::years(3));

    app.post("/settings/accounts")
        .acting_as(user)
        .form(form(&[
            ("name", "Doomed Loan"),
            ("bank_id", &bank.id.to_string()),
            ("currency_code", "EUR"),
            ("type", "loan"),
            ("balance", "900000"),
            ("annual_interest_rate", "5"),
            ("loan_term_months", "120"),
            ("loan_start_date", &start.to_string()),
            ("original_amount", "1000000"),
        ]))
        .await
}

#[laravel::test]
async fn a_loan_whose_history_fails_leaves_neither_the_account_nor_its_balance(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let bank = Bank::factory().create().await?;
    // The opening balance comes before the loan's terms, and its history after them.
    let detailed = AtomicBool::new(false);
    laravel::db::manager().before_executing(move |query| {
        if query.sql.starts_with("insert into `loan_details`") {
            detailed.store(true, Ordering::SeqCst);
        } else if detailed.load(Ordering::SeqCst) && query.sql.contains("`account_balances`") {
            return Err(laravel::Error::msg("Balance history failed"));
        }

        Ok(())
    });

    create_old_loan(&app, &user, &bank).await.assert_status(500);

    assert!(Account::first_where(Account::user_id.eq(user.id)).await?.is_none());
    app.assert_database_empty("loan_details").await;
    // Read past the failure above, which matches the table quoted.
    let balances: Option<i64> = laravel::db::default_connection()?
        .query("select count(*) from account_balances")
        .scalar()
        .await?;
    assert_eq!(balances, Some(0));

    Ok(())
}

#[laravel::test]
async fn a_loan_rolled_back_does_not_queue_its_older_history(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = create!(User::factory() { currency_code: "USD" }).await?;
    let bank = Bank::factory().create().await?;
    laravel::db::manager().before_executing(|query| {
        // The first account sets the user's currency, once the loan and its history are written.
        if query.sql.starts_with("update `users` set `currency_code`") {
            return Err(laravel::Error::msg("Currency sync failed"));
        }

        Ok(())
    });

    create_old_loan(&app, &user, &bank).await.assert_status(500);

    queue.assert_not_pushed::<GenerateHistoricalLoanBalancesJob>();
    assert!(Account::first_where(Account::user_id.eq(user.id)).await?.is_none());

    Ok(())
}
