//! `email:monthly-summary-preview` (`PreviewMonthlySummaryCommandTest.php`): a local tool, but two
//! of its details are easy to get wrong and impossible to notice by eye: previews arriving in the
//! wrong language, and every case looking identical.

use app::enums::CategoryType;
use app::mail::drip::{MonthlySummaryEmail, MonthlySummaryReminderEmail};
use app::models::{Account, Category, MonthlySummary, Transaction, User};
use app::services::monthly_summary::card::DISK;
use laravel::mail::{self, MailFake};
use laravel::model::create;
use laravel::storage;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

mod support;

use support::chromium::{chromium, renders};

/// A Spanish reader with the last two months booked.
async fn preview_source() -> laravel::Result<User> {
    let user = create!(User::factory().onboarded() { currency_code: "EUR", locale: Some("es".to_owned()) }).await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let this_month = laravel::now().date().first_of_month();
    for ago in [1, 2] {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: Some(category.id),
            currency_code: "EUR",
            amount: -50000,
            transaction_date: this_month.saturating_sub(ago.months()).saturating_add(3.days()),
        })
        .await?;
    }

    Ok(user)
}

fn sent(fake: &MailFake) -> usize {
    fake.sent::<MonthlySummaryEmail>().len() + fake.sent::<MonthlySummaryReminderEmail>().len()
}

#[laravel::test]
async fn every_state_of_the_report_goes_out_in_one_go(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let source = preview_source().await?;

    app.command(&format!(
        "email:monthly-summary-preview look@whisper.test --source={}",
        source.email
    ))
    .await
    .assert_successful();

    assert_eq!(sent(&fake), 6);
    fake.assert_sent::<MonthlySummaryReminderEmail>();

    Ok(())
}

/// The email carries one card; the screen puts all of them up. Nor may a look at a report cost a
/// real reader the pictures of their older ones.
#[laravel::test]
async fn it_draws_every_card_the_screen_shows_and_keeps_the_earlier_months(app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (chromium, _) = chromium();
    let _mail = mail::fake();
    let source = preview_source().await?;
    let mut space_owner = source.clone();
    let space = space_owner.active_space().await?;
    let earlier = create!(MonthlySummary::factory() {
        user_id: source.id,
        space_id: space.id,
        period: "2020-01",
    })
    .await?;
    let earlier_card = format!("monthly-summaries/{}/net_worth-feed-light-es.png", earlier.id);
    storage::disk(DISK)?.put(&earlier_card, "png").await?;

    app.command(&format!(
        "email:monthly-summary-preview look@whisper.test --source={} --type=pro",
        source.email
    ))
    .await
    .assert_successful();

    assert_eq!(renders(&chromium), 1, "every card in one browser run");
    disk.assert_exists(&earlier_card).await;

    Ok(())
}

/// Queued, the mail would be rebuilt from the stored summary and the unsaved "incomplete" flag
/// would disappear: every preview would then look the same.
#[laravel::test]
async fn it_sends_now_rather_than_queueing_so_the_cases_stay_apart(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let source = preview_source().await?;

    app.command(&format!(
        "email:monthly-summary-preview look@whisper.test --source={}",
        source.email
    ))
    .await
    .assert_successful();

    assert!(fake.queued::<MonthlySummaryEmail>().is_empty());
    assert!(fake.queued::<MonthlySummaryReminderEmail>().is_empty());
    assert!(
        fake.sent::<MonthlySummaryEmail>()
            .iter()
            .any(|mail| !mail.mailable().summary.complete)
    );

    Ok(())
}

/// The preview goes to a bare address, which has no language of its own: the reader's is used.
#[laravel::test]
async fn it_previews_in_the_readers_language_not_the_consoles(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let source = preview_source().await?;

    app.command(&format!(
        "email:monthly-summary-preview look@whisper.test --source={}",
        source.email
    ))
    .await
    .assert_successful();

    fake.assert_sent_where::<MonthlySummaryEmail>(|mail| {
        mail.html().is_some_and(|html| html.contains("Ver el informe"))
    });
    fake.assert_sent_where::<MonthlySummaryReminderEmail>(|mail| mail.subject().starts_with("Tu resumen de"));

    Ok(())
}

#[laravel::test]
async fn it_refuses_an_address_that_is_not_one(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();

    app.command("email:monthly-summary-preview not-an-address")
        .await
        .assert_failed();

    assert_eq!(sent(&fake), 0);

    Ok(())
}

/// Every slug, because a label with no matching case would send nothing and still succeed.
#[laravel::test]
async fn it_sends_one_case_only_when_asked_for_one(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let source = preview_source().await?;

    for (case, reminder) in [
        ("pro", false),
        ("free", false),
        ("pro-without-ai", false),
        ("short-closed-month", false),
        ("first-month", false),
        ("reminder", true),
    ] {
        let fake = mail::fake();

        app.command(&format!(
            "email:monthly-summary-preview look@whisper.test --source={} --type={case}",
            source.email
        ))
        .await
        .assert_successful();

        assert_eq!(sent(&fake), 1, "{case}");
        assert_eq!(
            fake.sent::<MonthlySummaryReminderEmail>().len(),
            usize::from(reminder),
            "{case}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn it_refuses_a_case_it_does_not_have(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let source = preview_source().await?;

    app.command(&format!(
        "email:monthly-summary-preview look@whisper.test --source={} --type=pro-with-sprinkles",
        source.email
    ))
    .await
    .assert_failed()
    .assert_error_output_contains("short-closed-month");

    assert_eq!(sent(&fake), 0);

    Ok(())
}

/// The model isn't ported (D5): `--ai` says so and the sample text stands in, as PHP does when
/// the model has nothing to give. Nothing is stored either way.
#[laravel::test]
async fn ai_falls_back_to_the_sample_text_and_stores_nothing(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let source = preview_source().await?;

    app.command(&format!(
        "email:monthly-summary-preview look@whisper.test --source={} --type=pro --ai",
        source.email
    ))
    .await
    .assert_successful()
    .assert_error_output_contains("falling back to the sample text");

    fake.assert_sent_where::<MonthlySummaryEmail>(|mail| {
        mail.mailable()
            .analysis
            .as_deref()
            .is_some_and(|analysis| analysis.contains("[TEXTO DE MUESTRA]"))
    });
    assert!(
        !MonthlySummary::query()
            .filter(MonthlySummary::ai_analysis.is_not_null())
            .exists()
            .await?
    );

    Ok(())
}
