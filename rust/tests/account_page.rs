//! `AccountController::show`, the account's own page, ported from the show cases of
//! `tests/Feature/AccountControllerTest.php`, `LoanTest.php`, `RealEstateTest.php` and
//! `CreditCardStatementTest.php`.

use app::enums::AccountType;
use app::models::{
    Account, AccountBalance, AutomationRule, Bank, Category, CreditCardDetail, Label, LoanDetail, RealEstateDetail,
    Transaction, User,
};
use app::services::loan_amortization::{self, LoanTerms};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::json;
use std::str::FromStr;

async fn onboarded_user() -> laravel::Result<User> {
    User::factory().onboarded().create().await
}

fn show_url(account: &Account) -> String {
    format!("/accounts/{}", account.id)
}

#[laravel::test]
async fn guests_are_sent_to_sign_up(app: Application) -> laravel::Result<()> {
    let account = Account::factory().create().await?;

    app.get(show_url(&account))
        .await
        .assert_redirect_to("http://localhost/register");

    Ok(())
}

#[laravel::test]
async fn owners_see_their_account_with_its_bank(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let bank = create!(Bank::factory() { name: "Test Bank" }).await?;
    let account = create!(Account::factory() { user_id: user.id, bank_id: bank.id }).await?;

    app.get(show_url(&account))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("Accounts/Show")
        .equals("account.id", account.id.to_string())
        .equals("account.bank.name", "Test Bank");

    Ok(())
}

#[laravel::test]
async fn another_users_account_is_forbidden_and_a_deleted_one_missing(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let other = Account::factory().create().await?;
    let mut deleted = create!(Account::factory() { user_id: user.id }).await?;
    let now = laravel::now().timestamp();
    update!(deleted { deleted_at: now }).await?;

    app.get(show_url(&other)).acting_as(&user).await.assert_forbidden();
    app.get(show_url(&deleted)).acting_as(&user).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_ledger_is_deferred_and_holds_only_the_accounts_rows(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;
    let other = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;
    let today = user.local_today();
    let older = create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        transaction_date: today - 3.days(),
    })
    .await?;
    let newer =
        create!(Transaction::factory() { user_id: user.id, account_id: account.id, transaction_date: today }).await?;
    create!(Transaction::factory() { user_id: user.id, account_id: other.id }).await?;

    let page = app.get(show_url(&account)).acting_as(&user).await.assert_inertia();
    page.missing("transactions");
    page.load_deferred_props()
        .await
        .has_count("transactions", 2)
        .equals("transactions.0.id", newer.id.to_string())
        .equals("transactions.1.id", older.id.to_string());

    Ok(())
}

#[laravel::test]
async fn an_account_without_a_ledger_sends_no_rows(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, r#type: AccountType::Investment }).await?;
    create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;

    app.get(show_url(&account))
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("transactions", 0);

    Ok(())
}

/// A split part carries only the columns PHP selects of its siblings.
#[laravel::test]
async fn a_split_part_carries_its_siblings(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;
    let mut original =
        create!(Transaction::factory() { user_id: user.id, account_id: account.id, amount: -6000_i64 }).await?;
    for amount in [-4000_i64, -2000] {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            amount,
            split_parent_id: original.id,
        })
        .await?;
    }
    let now = laravel::now().timestamp();
    update!(original { deleted_at: now }).await?;

    app.get(show_url(&account))
        .acting_as(&user)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .has_count("transactions", 2)
        .has_count("transactions.0.split_siblings", 2)
        .first("transactions.0.split_siblings", |sibling| {
            sibling
                .has("id")
                .has("split_parent_id")
                .has("category_id")
                .has("amount")
                .missing("description")
        });

    Ok(())
}

#[laravel::test]
async fn the_page_lists_what_the_transaction_tools_pick_from(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    for _ in 0..3 {
        create!(Category::factory() { user_id: user.id }).await?;
    }
    let label = create!(Label::factory() { user_id: user.id, name: "Groceries" }).await?;
    let mut rule = create!(AutomationRule::factory() { user_id: user.id, title: "Apply groceries label" }).await?;
    rule.sync_labels(&[label.id]).await?;
    let own_bank = create!(Bank::factory() { user_id: user.id }).await?;
    Bank::factory().create().await?;

    app.get(show_url(&account))
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("categories", 3)
        .has_count("accounts", 1)
        .has_count("banks", 1)
        .equals("banks.0.id", own_bank.id.to_string())
        .has_count("labels", 1)
        .equals("labels.0.id", label.id.to_string())
        .has_count("automationRules", 1)
        .equals("automationRules.0.id", rule.id.to_string());

    Ok(())
}

#[laravel::test]
async fn a_loan_carries_its_terms_and_the_payment_from_its_latest_balance(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory().loan() { user_id: user.id }).await?;
    let today = user.local_today();
    let detail = create!(LoanDetail::factory() {
        account_id: account.id,
        annual_interest_rate: laravel::numeric::Decimal::from_str("4.110").expect("a rate"),
        loan_term_months: 333,
        start_date: today - 138.months(),
        original_amount: 7_991_346_i64,
    })
    .await?;
    create!(AccountBalance::factory() { account_id: account.id, balance: 4_489_670_i64, balance_date: today - 5.days() })
        .await?;

    let remaining = loan_amortization::remaining_months(&detail, today);
    let expected = LoanTerms {
        principal: 4_489_670,
        term_months: remaining,
        ..LoanTerms::of(&detail)
    }
    .monthly_payment();

    app.get(show_url(&account))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("account.loan_detail.annual_interest_rate", "4.110")
        .equals("account.loan_detail.loan_term_months", 333)
        .equals("account.loan_detail.original_amount", 7_991_346)
        .equals("account.loan_detail.monthly_payment", expected)
        .equals("account.loan_detail.remaining_months", remaining);

    Ok(())
}

#[laravel::test]
async fn a_loan_without_terms_or_a_checking_account_has_no_loan_detail(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let loan = create!(Account::factory().loan() { user_id: user.id }).await?;
    let checking = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;

    for account in [&loan, &checking] {
        app.get(show_url(account))
            .acting_as(&user)
            .await
            .assert_inertia()
            .missing("account.loan_detail")
            .missing("account.real_estate_detail")
            .missing("account.available_loan_accounts")
            .missing("account.credit_card_statement");
    }

    Ok(())
}

#[laravel::test]
async fn a_property_carries_its_mortgage_and_its_equity(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let today = user.local_today();
    let loan_bank = create!(Bank::factory() { name: "Mortgage Bank" }).await?;
    let loan = create!(Account::factory().loan() { user_id: user.id, bank_id: loan_bank.id }).await?;
    create!(LoanDetail::factory() { account_id: loan.id, loan_term_months: 240 }).await?;
    create!(AccountBalance::factory() { account_id: loan.id, balance_date: today, balance: 20_000_000_i64 }).await?;
    create!(Account::factory().loan().archived() { user_id: user.id }).await?;
    Account::factory().loan().create().await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    create!(AccountBalance::factory() { account_id: property.id, balance_date: today, balance: 35_000_000_i64 })
        .await?;
    create!(RealEstateDetail::factory().with_linked_loan(&loan) { account_id: property.id, address: "456 Oak Ave" })
        .await?;

    app.get(show_url(&property))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("account.linked_loan_account_id", json!(null))
        .equals("account.real_estate_detail.address", "456 Oak Ave")
        .equals("account.real_estate_detail.linked_loan_account_id", loan.id.to_string())
        .equals("account.real_estate_detail.linked_loan_account.id", loan.id.to_string())
        .equals(
            "account.real_estate_detail.linked_loan_account.bank.name",
            "Mortgage Bank",
        )
        .equals("account.real_estate_detail.current_loan_balance", 20_000_000)
        .equals("account.real_estate_detail.current_market_value", 35_000_000)
        .equals("account.linked_loan_account.id", loan.id.to_string())
        .missing("account.linked_loan_account.loan_detail")
        .equals("account.loan_detail.loan_term_months", 240)
        .has("account.loan_detail.monthly_payment")
        .has_count("account.available_loan_accounts", 1)
        .equals("account.available_loan_accounts.0.id", loan.id.to_string())
        .equals("account.available_loan_accounts.0.loan_detail.loan_term_months", 240);

    Ok(())
}

#[laravel::test]
async fn a_property_without_a_mortgage_has_no_loan_balance(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let property = create!(Account::factory().real_estate() { user_id: user.id }).await?;
    create!(RealEstateDetail::factory() { account_id: property.id }).await?;

    app.get(show_url(&property))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("account.real_estate_detail.linked_loan_account", json!(null))
        .equals("account.real_estate_detail.current_market_value", 0)
        .missing("account.real_estate_detail.current_loan_balance")
        .missing("account.linked_loan_account")
        .has_count("account.available_loan_accounts", 0);

    Ok(())
}

#[laravel::test]
async fn a_credit_card_carries_its_detail_and_its_usage(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let card = create!(Account::factory().credit_card() { user_id: user.id }).await?;
    create!(CreditCardDetail::factory() {
        account_id: card.id,
        statement_closing_date: None::<laravel::time::civil::Date>,
        payment_due_date: None::<laravel::time::civil::Date>,
        credit_limit: 50_000_i64,
    })
    .await?;

    app.get(show_url(&card))
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("account.credit_card_detail.credit_limit", 50_000)
        .equals("account.credit_card_statement", json!(null))
        .equals("account.credit_card_usage.limit", 50_000)
        .equals("account.credit_card_usage.available", 50_000);

    Ok(())
}
