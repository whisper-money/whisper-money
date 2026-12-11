//! `App\Services\BudgetNotificationService` and `App\Mail\BudgetNotificationEmail`: which budget
//! email an assignment sends, and the email as PHP renders it (`BudgetNotificationTest.php`).

use app::enums::{BudgetNotificationType, CategoryType};
use app::locale::Translations;
use app::mail::BudgetNotificationEmail;
use app::mail::views::{self, BudgetNotice, NoticeLimit, NoticeTransaction};
use app::models::{Account, Budget, BudgetPeriod, Category, Transaction, User};
use app::services::budget_transactions::BudgetTransactions;
use app::support::money;
use laravel::mail::{self, QueuedEmail};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::{Date, date};
use serde::Deserialize;

struct Owner {
    user: User,
    account: Account,
    category: Category,
}

async fn an_owner(app: &Application) -> laravel::Result<Owner> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory() { currency_code: "USD", timezone: "UTC" }).await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;

    Ok(Owner {
        user,
        account,
        category,
    })
}

/// The toggles a budget is created with: new transaction, close to the limit, over it.
#[derive(Clone, Copy, Default)]
struct Toggles {
    new_transaction: bool,
    close: bool,
    over: bool,
}

/// `budgetPeriodFor()`: a budget over the owner's category with a period around today.
async fn budget_period(owner: &Owner, allocated: i64, toggles: Toggles) -> laravel::Result<BudgetPeriod> {
    let budget = create!(Budget::factory() {
        user_id: owner.user.id,
        notify_on_new_transaction: toggles.new_transaction,
        notify_on_close_to_limit: toggles.close,
        notify_on_over_limit: toggles.over,
    })
    .await?;
    budget.categories().attach(owner.category.id).await?;

    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 10, 5),
        end_date: date(2026, 11, 4),
        allocated_amount: allocated,
    })
    .await
}

/// `assignExpense()`: an expense of `amount` yesterday, assigned the way the listener does.
async fn assign_expense(owner: &Owner, amount: i64) -> laravel::Result<Transaction> {
    let transaction = record(owner, date(2026, 10, 14), -amount).await?;
    BudgetTransactions::default()
        .assign_transaction(transaction.clone(), true)
        .await?;

    Ok(transaction)
}

async fn record(owner: &Owner, day: Date, amount: i64) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: owner.user.id,
        account_id: owner.account.id,
        category_id: Some(owner.category.id),
        transaction_date: day,
        amount,
        currency_code: "USD",
    })
    .await
}

fn of_type(kind: BudgetNotificationType) -> impl Fn(&QueuedEmail<BudgetNotificationEmail>) -> bool {
    move |queued| queued.mailable().r#type == kind
}

/// A case of `fixtures/budget-mails-by-php.json`.
#[derive(Deserialize)]
struct RenderedByPhp {
    locale: String,
    input: Input,
    html: String,
    text: String,
}

#[derive(Deserialize)]
struct Input {
    r#type: BudgetNotificationType,
    user_name: String,
    budget_name: String,
    budget_id: String,
    currency: String,
    allocated: i64,
    spent: i64,
    period_start: Date,
    period_end: Date,
    transaction: Option<TransactionInput>,
}

#[derive(Deserialize)]
struct TransactionInput {
    description: String,
    amount: i64,
}

fn app_like_the_fixtures() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

/// Every kind of budget email over random figures, currencies, names, descriptions and
/// languages, as `budget-mails-by-php.php` rendered them: the same bytes, both parts.
#[laravel::test(app = app_like_the_fixtures)]
async fn budget_mails_render_as_php_renders_them(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T12:00:00Z".parse::<Timestamp>()?);
    let cases: Vec<RenderedByPhp> = serde_json::from_str(include_str!("fixtures/budget-mails-by-php.json"))?;

    for (index, case) in cases.iter().enumerate() {
        let lines = Translations::of(&case.locale);
        let input = &case.input;
        let currency = input.currency.as_str();
        let budget_url = format!("https://app.test/budgets/{}", input.budget_id);
        let remaining = input.allocated - input.spent;
        let notice = BudgetNotice {
            kind: input.r#type,
            user_name: &input.user_name,
            budget_name: &input.budget_name,
            budget_url: &budget_url,
            settings_url: "https://app.test/settings/notifications",
            transaction: input.transaction.as_ref().map(|transaction| NoticeTransaction {
                description: &transaction.description,
                amount: money::format(transaction.amount.abs(), currency),
            }),
            period: (input.period_start, input.period_end),
            spent: money::format(input.spent, currency),
            limit: (input.allocated > 0).then(|| NoticeLimit {
                allocated: money::format(input.allocated, currency),
                remaining: money::format(remaining.abs(), currency),
                is_over: input.spent >= input.allocated,
            }),
        };
        let mail = views::budget_notification(&lines, &case.locale, &notice);

        assert_eq!(mail.text(&lines), case.text, "the text of case {index}");
        assert_eq!(mail.html(&lines), case.html, "the HTML of case {index}");
    }

    Ok(())
}

#[laravel::test]
async fn sends_a_new_transaction_email_when_the_budget_opts_in(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    budget_period(
        &owner,
        100_000,
        Toggles {
            new_transaction: true,
            ..Toggles::default()
        },
    )
    .await?;

    assign_expense(&owner, 1000).await?;

    fake.assert_queued_where::<BudgetNotificationEmail>(|queued| {
        of_type(BudgetNotificationType::NewTransaction)(queued) && queued.has_to(&owner.user.email)
    });

    Ok(())
}

#[laravel::test]
async fn does_not_send_a_new_transaction_email_when_the_budget_opts_out(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    budget_period(&owner, 100_000, Toggles::default()).await?;

    assign_expense(&owner, 1000).await?;

    fake.assert_queued_times::<BudgetNotificationEmail>(0);

    Ok(())
}

#[laravel::test]
async fn sends_an_over_limit_email_once_the_limit_is_exceeded(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    budget_period(
        &owner,
        1000,
        Toggles {
            over: true,
            ..Toggles::default()
        },
    )
    .await?;

    assign_expense(&owner, 1500).await?;

    fake.assert_queued_where::<BudgetNotificationEmail>(of_type(BudgetNotificationType::OverLimit));

    Ok(())
}

#[laravel::test]
async fn sends_a_close_to_limit_email_at_90_percent_of_the_limit(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    budget_period(
        &owner,
        1000,
        Toggles {
            close: true,
            ..Toggles::default()
        },
    )
    .await?;

    assign_expense(&owner, 900).await?;

    fake.assert_queued_where::<BudgetNotificationEmail>(of_type(BudgetNotificationType::CloseToLimit));

    Ok(())
}

#[laravel::test]
async fn a_single_limit_crossing_transaction_sends_only_the_over_limit_email(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    budget_period(
        &owner,
        1000,
        Toggles {
            new_transaction: true,
            close: true,
            over: true,
        },
    )
    .await?;

    let transaction = assign_expense(&owner, 1500).await?;

    fake.assert_queued_times::<BudgetNotificationEmail>(1);
    fake.assert_queued_where::<BudgetNotificationEmail>(|queued| {
        of_type(BudgetNotificationType::OverLimit)(queued)
            && queued
                .mailable()
                .transaction
                .as_ref()
                .is_some_and(|sent| sent.id == transaction.id)
            && queued.has_to(&owner.user.email)
    });

    Ok(())
}

#[laravel::test]
async fn does_not_resend_the_over_limit_email_on_later_transactions(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    budget_period(
        &owner,
        1000,
        Toggles {
            over: true,
            ..Toggles::default()
        },
    )
    .await?;

    assign_expense(&owner, 1500).await?;
    assign_expense(&owner, 200).await?;

    fake.assert_queued_times::<BudgetNotificationEmail>(1);

    Ok(())
}

#[laravel::test]
async fn re_notifies_over_limit_after_spending_drops_below_the_threshold_and_crosses_again(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    budget_period(
        &owner,
        1000,
        Toggles {
            over: true,
            ..Toggles::default()
        },
    )
    .await?;

    assign_expense(&owner, 1500).await?;
    let refund = record(&owner, date(2026, 10, 14), 1400).await?;
    BudgetTransactions::default().assign_transaction(refund, true).await?;
    assign_expense(&owner, 1500).await?;

    fake.assert_queued_times::<BudgetNotificationEmail>(2);

    Ok(())
}

#[laravel::test]
async fn does_not_send_close_or_over_emails_when_the_budget_has_no_limit(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    budget_period(
        &owner,
        0,
        Toggles {
            new_transaction: true,
            close: true,
            over: true,
        },
    )
    .await?;

    assign_expense(&owner, 5000).await?;

    fake.assert_queued_times::<BudgetNotificationEmail>(1);
    fake.assert_queued_where::<BudgetNotificationEmail>(of_type(BudgetNotificationType::NewTransaction));

    Ok(())
}

#[laravel::test]
async fn historical_backfill_assignment_sends_no_emails(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let period = budget_period(
        &owner,
        1000,
        Toggles {
            new_transaction: true,
            over: true,
            ..Toggles::default()
        },
    )
    .await?;
    let _queue = laravel::queue::fake();
    for _ in 0..3 {
        record(&owner, date(2026, 10, 13), -800).await?;
    }

    let fake = mail::fake();
    BudgetTransactions::default()
        .assign_historical_transactions_to_period(&period)
        .await?;

    fake.assert_queued_times::<BudgetNotificationEmail>(0);

    Ok(())
}

#[laravel::test]
async fn notifies_over_limit_when_the_preference_is_enabled_while_already_over(
    app: Application,
) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let fake = mail::fake();
    let period = budget_period(&owner, 1000, Toggles::default()).await?;

    assign_expense(&owner, 1500).await?;
    fake.assert_queued_times::<BudgetNotificationEmail>(0);

    let mut budget = Budget::find(period.budget_id).await?.expect("the budget");
    update!(budget {
        notify_on_over_limit: true
    })
    .await?;
    assign_expense(&owner, 100).await?;

    fake.assert_queued_where::<BudgetNotificationEmail>(of_type(BudgetNotificationType::OverLimit));

    Ok(())
}

#[laravel::test]
async fn emails_about_the_period_in_progress_on_the_users_today(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    // 1 November 00:30 UTC is still 31 October in Buenos Aires.
    app.travel_to("2026-11-01T00:30:00Z".parse::<Timestamp>()?);
    let fake = mail::fake();
    let mut user = owner.user.clone();
    update!(user {
        timezone: "America/Argentina/Buenos_Aires"
    })
    .await?;
    let budget = create!(Budget::factory() { user_id: user.id, notify_on_new_transaction: true }).await?;
    budget.categories().attach(owner.category.id).await?;
    create!(BudgetPeriod::factory() {
        budget_id: budget.id,
        start_date: date(2026, 10, 1),
        end_date: date(2026, 10, 31),
        allocated_amount: 100_000,
    })
    .await?;

    let transaction = record(&owner, date(2026, 10, 31), -1000).await?;
    BudgetTransactions::default()
        .assign_transaction(transaction, true)
        .await?;

    fake.assert_queued::<BudgetNotificationEmail>();

    Ok(())
}

/// `renders every budget notification email variant`: each names the budget and links to the
/// notification settings, with the owner's share of the transaction.
#[laravel::test]
async fn renders_every_budget_notification_email_variant(app: Application) -> laravel::Result<()> {
    let owner = an_owner(&app).await?;
    let period = budget_period(&owner, 5000, Toggles::default()).await?;
    let transaction = record(&owner, date(2026, 10, 14), -6000).await?;
    BudgetTransactions::default()
        .assign_transaction(transaction.clone(), true)
        .await?;
    let budget = Budget::find(period.budget_id).await?.expect("the budget");

    let fake = mail::fake();
    for kind in [
        BudgetNotificationType::NewTransaction,
        BudgetNotificationType::CloseToLimit,
        BudgetNotificationType::OverLimit,
    ] {
        mail::to(owner.user.email.as_str())
            .queue(BudgetNotificationEmail {
                user: owner.user.clone(),
                budget: budget.clone(),
                period: period.clone(),
                r#type: kind,
                transaction: Some(transaction.clone()),
                spent: period.spent_amount().await?,
            })
            .await?;
        fake.assert_queued_where::<BudgetNotificationEmail>(|queued| {
            let html = queued.html().unwrap_or_default();
            of_type(kind)(queued) && html.contains(&budget.name) && html.contains("/settings/notifications")
        });
    }

    Ok(())
}
