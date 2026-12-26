//! The monthly report email: what it says, who sees the analysis, and the job that sends it
//! (`MonthlySummaryEmailTest.php`).

use app::enums::DripEmailType;
use app::http::handlers::email_unsubscribe;
use app::jobs::drip::{SendMonthlySummaryEmailJob, WarmMonthlySummaryCardsJob};
use app::mail::drip::MonthlySummaryEmail;
use app::models::{Achievement, AiConsent, MonthlySummary, Space, User, UserMailLog, UserSetting};
use app::services::monthly_summary::card::DISK;
use app::services::monthly_summary::card_picker;
use app::services::monthly_summary::email::{Tile, Tone, present};
use app::services::monthly_summary::report::Report;
use app::support::dates::month_name;
use app::support::figures::{money_in, number};
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue;
use laravel::storage;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::support::chromium::{chromium, renders};

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

fn app_with_the_analysis_off() -> Application {
    app::testing::configure()
        .with_env("AI_MONTHLY_SUMMARY_ENABLED", "false")
        .create()
}

fn app_with_subscriptions_and_the_analysis_off() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("AI_MONTHLY_SUMMARY_ENABLED", "false")
        .create()
}

async fn reader_in(locale: &str) -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", locale: Some(locale.to_owned()) }).await
}

/// A summary belonging to a fresh reader, with every section filled.
async fn sent_summary_for(user: Option<User>) -> laravel::Result<MonthlySummary> {
    let mut user = match user {
        Some(user) => user,
        None => reader_in("en").await?,
    };
    let space = user.active_space().await?;

    create!(MonthlySummary::factory() { user_id: user.id, space_id: space.id }).await
}

/// The fixture summary with parts of its payload replaced, as `array_replace_recursive` does.
async fn summary_with(overrides: Value) -> laravel::Result<MonthlySummary> {
    let summary = sent_summary_for(None).await?;
    let mut payload = summary.payload.clone();
    replace_recursive(&mut payload, overrides);
    update!(MonthlySummary::query().filter(MonthlySummary::id.eq(summary.id)) { payload: payload }).await?;

    MonthlySummary::find_or_fail(summary.id).await
}

fn replace_recursive(base: &mut Value, overrides: Value) {
    match (base, overrides) {
        (Value::Object(base), Value::Object(overrides)) => {
            for (key, value) in overrides {
                match base.get_mut(&key) {
                    Some(existing) if existing.is_object() || existing.is_array() => replace_recursive(existing, value),
                    _ => {
                        base.insert(key, value);
                    }
                }
            }
        }
        (Value::Array(base), Value::Array(overrides)) => {
            for (index, value) in overrides.into_iter().enumerate() {
                match base.get_mut(index) {
                    Some(existing) => replace_recursive(existing, value),
                    None => base.push(value),
                }
            }
        }
        (base, overrides) => *base = overrides,
    }
}

async fn owner(summary: &MonthlySummary) -> laravel::Result<User> {
    User::find_or_fail(summary.user_id).await
}

async fn email(summary: &MonthlySummary, analysis: Option<&str>, pro: bool) -> laravel::Result<MonthlySummaryEmail> {
    MonthlySummaryEmail::new(
        owner(summary).await?,
        summary.clone(),
        analysis.map(str::to_owned),
        None,
        pro,
        None,
    )
    .await
}

/// The HTML the reader gets.
async fn rendered(mail: MonthlySummaryEmail) -> laravel::Result<String> {
    let fake = mail::fake();
    mail::to("reader@example.com").queue(mail).await?;

    Ok(fake.queued::<MonthlySummaryEmail>()[0]
        .html()
        .expect("an HTML part")
        .to_owned())
}

async fn kpis(summary: &MonthlySummary) -> laravel::Result<Vec<Tile>> {
    Ok(present(&owner(summary).await?, summary, "en", false).await?.kpis)
}

fn month_of(summary: &MonthlySummary) -> &'static str {
    month_name(summary.period_start(), "en")
}

#[laravel::test]
async fn it_talks_in_percentages_and_points_into_the_report(_app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;

    let html = rendered(email(&summary, None, false).await?).await?;

    assert!(html.contains("You saved 35.5% of what you earned in"));
    assert!(html.contains("+2.0%"), "the net worth tile");
    assert!(html.contains("-4.1%"), "the spending tile");
    assert!(html.contains("4 of 6"), "the budgets tile");
    // Three tiles at most: the goal is fourth in line.
    assert!(!html.contains("Trip to Japan"));
    assert!(html.contains("See the full report"));
    assert!(html.contains(&format!("http://localhost/summaries/{}?", summary.id)));
    assert!(html.contains("Inside: every figure in detail and 2 things to close"));
    for gone in ["The rest of", "BBVA", "Sort them out", "Or share something else"] {
        assert!(!html.contains(gone), "{gone}");
    }

    Ok(())
}

#[laravel::test]
async fn a_month_that_spent_more_than_it_earned_is_said_as_a_percentage(_app: Application) -> laravel::Result<()> {
    let summary =
        summary_with(json!({ "cashflow": { "savings_rate": -12.4, "net": -47740, "income": 385000 } })).await?;

    let html = rendered(email(&summary, Some("Sample."), true).await?).await?;

    assert!(html.contains("You spent 12.4% more than you earned in"));
    assert!(html.contains("what made you spend more than you earned"));
    assert!(!html.contains("477.40"));
    // The app still names the shortfall in money.
    assert!(Report::new(&summary, "en", "en").headline().contains("477.40"));

    Ok(())
}

#[laravel::test]
async fn a_month_with_nothing_to_measure_against_leads_with_no_figure(_app: Application) -> laravel::Result<()> {
    let summary = summary_with(json!({ "cashflow": { "savings_rate": 0.0, "net": 0, "income": 0 } })).await?;

    let html = rendered(email(&summary, None, false).await?).await?;

    assert!(html.contains(&format!("This is how your {} went.", month_of(&summary))));

    Ok(())
}

#[laravel::test]
async fn only_a_previous_month_there_is_is_compared_against(_app: Application) -> laravel::Result<()> {
    let summary = summary_with(json!({
        "has_history": false,
        "budgets": { "total": 0, "met": 0, "overspent": [] },
    }))
    .await?;

    // No net worth or spending change on a first month, no budgets set: the goal is the one tile
    // left.
    assert_eq!(
        kpis(&summary).await?,
        [Tile {
            value: "62.0%".into(),
            label: "Trip to Japan".into(),
            sub: "of the goal".into(),
            tone: None,
        }]
    );

    Ok(())
}

#[laravel::test]
async fn a_change_against_a_zero_or_negative_base_is_skipped(_app: Application) -> laravel::Result<()> {
    let summary = summary_with(json!({
        "net_worth": { "previous": -50000, "diff_percent": 120.0 },
        "cashflow": { "previous": { "expense": 0 } },
        "goal": null,
    }))
    .await?;

    let labels: Vec<String> = kpis(&summary).await?.into_iter().map(|tile| tile.label).collect();

    assert_eq!(labels, ["Budgets"]);

    Ok(())
}

#[laravel::test]
async fn the_strip_goes_when_no_tile_has_anything_to_say(_app: Application) -> laravel::Result<()> {
    let summary = summary_with(json!({
        "has_history": false,
        "budgets": { "total": 0, "met": 0, "overspent": [] },
        "goal": null,
    }))
    .await?;

    assert!(
        !rendered(email(&summary, None, false).await?)
            .await?
            .contains("font-size:22px")
    );
    assert!(kpis(&summary).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_change_is_coloured_by_whether_it_is_good_news(_app: Application) -> laravel::Result<()> {
    let summary = summary_with(json!({
        "net_worth": { "diff_percent": -0.9 },
        "cashflow": { "expense_change_percent": 18.2 },
    }))
    .await?;

    let tones: Vec<Option<Tone>> = kpis(&summary).await?.into_iter().map(|tile| tile.tone).collect();

    assert_eq!(tones, [Some(Tone::Bad), Some(Tone::Bad), None]);

    Ok(())
}

#[laravel::test]
async fn a_change_that_rounds_to_nothing_is_unsigned_and_uncoloured(_app: Application) -> laravel::Result<()> {
    let summary = summary_with(json!({ "net_worth": { "diff_percent": 0.04 } })).await?;

    let tile = kpis(&summary).await?.remove(0);

    assert_eq!((tile.value.as_str(), tile.tone), ("0.0%", None));

    Ok(())
}

#[laravel::test]
async fn the_months_medals_are_counted_under_the_main_button(_app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;
    create!(Achievement::factory().key("streaks.1") {
        user_id: summary.user_id,
        space_id: summary.space_id,
        achieved_on: summary.period_start(),
    })
    .await?;

    let inside = present(&owner(&summary).await?, &summary, "en", true).await?.inside;

    assert_eq!(
        inside,
        format!(
            "Inside: every figure in detail, 1 new medal and 3 things to close {}.",
            month_of(&summary)
        )
    );

    Ok(())
}

#[laravel::test]
async fn a_reader_with_an_analysis_is_told_it_waits_in_the_report_without_a_word_of_it(
    _app: Application,
) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;
    let analysis = "It came from spending less.\n\nHousing is the one that will repeat.";

    let html = rendered(email(&summary, Some(analysis), true).await?).await?;

    assert!(html.contains("is waiting in the report: what moved that 35.5%"));
    assert!(html.contains("Read my analysis"));
    assert!(html.contains("utm_content=analysis#analysis"));
    assert!(html.contains("never from your individual transactions"));
    assert!(!html.contains("It came from spending less."));
    assert!(!html.contains("Housing is the one that will repeat."));

    Ok(())
}

const SAMPLE_ANALYSIS_WITH_AMOUNTS: &str = "Groceries went up 149 € and Transport another 64 €.";

/// Every amount the fixture holds, as the app would print it and as a bare number.
fn amounts_in(summary: &MonthlySummary) -> Vec<String> {
    let cents = [
        "net_worth.current",
        "net_worth.previous",
        "net_worth.diff",
        "cashflow.income",
        "cashflow.expense",
        "cashflow.net",
        "categories.total",
        "categories.top.0.amount",
        "invested.value",
        "invested.gain",
        "invested.contributed",
        "goal.saved",
        "goal.target",
        "todos.uncategorised.amount",
        "budgets.overspent.0.over_by",
        "budgets.overspent.1.over_by",
    ]
    .iter()
    .filter_map(|path| figure_at(&summary.payload, path).as_i64().map(i64::abs))
    // The net worth medals either side of the fixture's figure.
    .chain([10_000_000, 25_000_000])
    .filter(|cents| *cents != 0);

    cents
        .flat_map(|cents| {
            #[allow(clippy::cast_precision_loss, reason = "cents of a fixture")]
            let bare = number(cents as f64 / 100.0, "en", 2);
            [money_in(cents, "EUR", "en", None), bare]
        })
        .collect()
}

fn figure_at<'a>(payload: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(payload, |value, key| match key.parse::<usize>() {
        Ok(index) => &value[index],
        Err(_) => &value[key],
    })
}

async fn assert_no_amount_in_any_state() -> laravel::Result<()> {
    let states = [
        (Some(SAMPLE_ANALYSIS_WITH_AMOUNTS), true, json!({})),
        (None, true, json!({})),
        (None, false, json!({})),
        (
            Some(SAMPLE_ANALYSIS_WITH_AMOUNTS),
            true,
            json!({ "cashflow": { "savings_rate": -12.4, "net": -47740 } }),
        ),
        (
            Some(SAMPLE_ANALYSIS_WITH_AMOUNTS),
            true,
            json!({ "has_history": false }),
        ),
    ];
    for (analysis, pro, overrides) in states {
        let summary = summary_with(overrides).await?;
        create!(Achievement::factory().key("net_worth.4") {
            user_id: summary.user_id,
            space_id: summary.space_id,
            achieved_on: summary.period_start(),
        })
        .await?;
        let mail = MonthlySummaryEmail::new(
            owner(&summary).await?,
            summary.clone(),
            analysis.map(str::to_owned),
            Some("https://whisper.money/storage/card.png".to_owned()),
            pro,
            None,
        )
        .await?;
        let html = rendered(mail).await?;

        for symbol in ["€", "$", "£", "¥", "EUR"] {
            assert!(!html.contains(symbol), "{symbol} in the email");
        }
        for amount in amounts_in(&summary) {
            assert!(!html.contains(&amount), "{amount} in the email");
        }
    }

    Ok(())
}

/// The guard: an email sits in an inbox for years, so the monthly one never carries an amount.
#[laravel::test]
async fn it_never_carries_an_absolute_amount(_app: Application) -> laravel::Result<()> {
    assert_no_amount_in_any_state().await
}

#[laravel::test(app = app_with_subscriptions)]
async fn it_never_carries_an_absolute_amount_with_billing_on(_app: Application) -> laravel::Result<()> {
    assert_no_amount_in_any_state().await
}

#[laravel::test(app = app_with_subscriptions)]
async fn everyone_without_an_analysis_gets_the_same_locked_block(_app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;

    let html = rendered(email(&summary, None, false).await?).await?;

    assert!(html.contains("Standard tells you where from"));
    assert!(html.contains("See Standard"));
    assert!(!html.contains("never from your individual transactions"));

    Ok(())
}

/// Billing off means everyone is Pro: a reader who never granted AI consent is sent to the setting,
/// not to the paywall for something they already have.
#[laravel::test]
async fn a_paying_reader_is_pointed_at_the_ai_setting_instead_of_the_paywall(_app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;

    let html = rendered(email(&summary, None, false).await?).await?;

    assert!(html.contains("Turn AI on in Settings"));
    assert!(!html.contains("See Standard"));

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn a_reader_owed_an_analysis_is_told_it_could_not_be_written(_app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;

    let html = rendered(email(&summary, None, true).await?).await?;

    assert!(html.contains("We could not write your analysis this month"));
    for pitch in [
        "Standard tells you where from",
        "Turn AI on in Settings",
        "See Standard",
    ] {
        assert!(!html.contains(pitch), "{pitch}");
    }

    Ok(())
}

#[laravel::test]
async fn a_month_reported_incomplete_says_so(_app: Application) -> laravel::Result<()> {
    let mut user = reader_in("en").await?;
    let space = user.active_space().await?;
    let summary = create!(MonthlySummary::factory() { user_id: user.id, space_id: space.id, complete: false }).await?;

    let html = rendered(email(&summary, None, false).await?).await?;

    assert!(html.contains("the app has the fuller picture"));

    Ok(())
}

#[laravel::test]
async fn it_carries_a_one_click_unsubscribe_header(_app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;
    let fake = mail::fake();

    mail::to("reader@example.com")
        .queue(email(&summary, None, false).await?)
        .await?;

    let queued = fake.queued::<MonthlySummaryEmail>();
    let header = |name: &str| {
        queued[0]
            .headers()
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| panic!("no {name} header"))
    };
    assert_eq!(header("List-Unsubscribe-Post"), "List-Unsubscribe=One-Click");
    assert!(header("List-Unsubscribe").contains("unsubscribe/monthly-summary"));

    Ok(())
}

async fn send(app: &Application, summary: &MonthlySummary) -> laravel::Result<()> {
    app.job(SendMonthlySummaryEmailJob {
        user: owner(summary).await?,
        summary: summary.clone(),
    })
    .await
    .assert_succeeded();

    Ok(())
}

#[laravel::test]
async fn the_space_is_named_only_when_the_reader_can_see_more_than_one(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let summary = sent_summary_for(None).await?;

    send(&app, &summary).await?;

    fake.assert_queued_where::<MonthlySummaryEmail>(|mail| mail.mailable().space_name.is_none());

    Ok(())
}

#[laravel::test]
async fn the_send_is_recorded_once_per_month_and_space(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let summary = sent_summary_for(None).await?;

    send(&app, &summary).await?;
    send(&app, &summary).await?;

    fake.assert_queued_times::<MonthlySummaryEmail>(1);
    let logged = UserMailLog::query()
        .filter(
            UserMailLog::user_id.eq(summary.user_id)
                & UserMailLog::email_type.eq(DripEmailType::MonthlySummary)
                & UserMailLog::email_identifier.eq(format!("{}:{}", summary.period, summary.space_id)),
        )
        .count()
        .await?;
    assert_eq!(logged, 1);
    assert!(MonthlySummary::find_or_fail(summary.id).await?.sent_at.is_some());

    Ok(())
}

/// The emails worker is one process, so the screen's thirty pictures go to a job of their own.
#[laravel::test]
async fn the_screens_other_cards_are_left_to_a_job_of_their_own(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let _mail = mail::fake();
    let queue = queue::fake();
    let summary = sent_summary_for(None).await?;

    send(&app, &summary).await?;

    queue.assert_pushed_where::<WarmMonthlySummaryCardsJob>(|pushed| {
        pushed.queue() == "cards" && pushed.job().summary.id == summary.id && !pushed.job().pro
    });

    Ok(())
}

#[laravel::test]
async fn that_job_draws_the_chosen_card_and_every_alternative_in_one_run(app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (chromium, drawn) = chromium();
    let summary = sent_summary_for(None).await?;
    let alternatives = card_picker::alternatives(&summary.payload, Some(summary.card));
    assert!(!alternatives.is_empty());

    app.job(WarmMonthlySummaryCardsJob {
        summary: summary.clone(),
        pro: false,
    })
    .await
    .assert_succeeded();

    assert_eq!(renders(&chromium), 1);
    let kinds: Vec<String> = drawn
        .lock()
        .expect("the drawn cards")
        .iter()
        .filter(|(path, _)| path.ends_with("-feed-light-en.png"))
        .map(|(path, _)| {
            path.rsplit('/')
                .next()
                .unwrap_or_default()
                .replace("-feed-light-en.png", "")
        })
        .collect();
    let expected: Vec<String> = std::iter::once(summary.card)
        .chain(alternatives)
        .map(|kind| kind.as_str().to_owned())
        .collect();
    assert_eq!(kinds, expected);
    disk.assert_exists(&format!(
        "monthly-summaries/{}/{}-feed-light-en.png",
        summary.id,
        summary.card.as_str()
    ))
    .await;

    Ok(())
}

#[laravel::test]
async fn the_emails_card_is_drawn_in_the_readers_language_not_the_workers(app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let _mail = mail::fake();
    let _queue = queue::fake();
    let summary = sent_summary_for(Some(reader_in("es").await?)).await?;

    send(&app, &summary).await?;

    disk.assert_exists(&format!(
        "monthly-summaries/{}/{}-feed-light-es.png",
        summary.id,
        summary.card.as_str()
    ))
    .await;
    disk.assert_missing(&format!(
        "monthly-summaries/{}/{}-feed-light-en.png",
        summary.id,
        summary.card.as_str()
    ))
    .await;

    Ok(())
}

#[laravel::test]
async fn the_screens_cards_are_drawn_in_the_readers_language_too(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let summary = sent_summary_for(Some(reader_in("es").await?)).await?;

    app.job(WarmMonthlySummaryCardsJob {
        summary: summary.clone(),
        pro: false,
    })
    .await
    .assert_succeeded();

    let drawn = drawn.lock().expect("the drawn cards");
    assert!(!drawn.is_empty());
    assert!(drawn.iter().all(|(path, _)| path.ends_with("-es.png")));

    Ok(())
}

/// The kill switch must not leave the send holding the report for a model it is never going to ask.
#[laravel::test(app = app_with_the_analysis_off)]
async fn while_switched_off_the_report_goes_out_on_the_first_pass(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let _queue = queue::fake();
    let summary = sent_summary_for(None).await?;
    create!(AiConsent::factory() { user_id: summary.user_id }).await?;

    send(&app, &summary).await?;

    fake.assert_queued_where::<MonthlySummaryEmail>(|mail| mail.mailable().analysis.is_none());
    let summary = MonthlySummary::find_or_fail(summary.id).await?;
    assert!(summary.sent_at.is_some());
    assert!(summary.ai_analysis.is_none());

    Ok(())
}

/// Neither the apology for an analysis never attempted nor a pitch for a feature nobody gets.
#[laravel::test(app = app_with_subscriptions_and_the_analysis_off)]
async fn while_switched_off_the_email_leaves_the_analysis_section_out(_app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;

    for pro in [true, false] {
        let html = rendered(email(&summary, None, pro).await?).await?;

        for section in [
            "Why this happened",
            "We could not write your analysis this month",
            "Standard tells you where from",
        ] {
            assert!(!html.contains(section), "{section}");
        }
    }

    Ok(())
}

#[laravel::test(app = app_with_the_analysis_off)]
async fn an_analysis_written_before_the_switch_is_still_pointed_at(_app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;

    let html = rendered(email(&summary, Some("Groceries drove it."), true).await?).await?;

    assert!(html.contains("Read my analysis"));
    assert!(!html.contains("Groceries drove it."));

    Ok(())
}

#[laravel::test]
async fn a_reader_who_turned_the_summary_off_gets_nothing(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let summary = sent_summary_for(None).await?;
    let switched = update!(UserSetting::query().filter(UserSetting::user_id.eq(summary.user_id)) {
        notify_monthly_summary: false,
    })
    .await?;
    if switched == 0 {
        create!(UserSetting::factory() { user_id: summary.user_id, notify_monthly_summary: false }).await?;
    }

    send(&app, &summary).await?;

    fake.assert_queued_times::<MonthlySummaryEmail>(0);

    Ok(())
}

/// A ratio against a near-zero denominator is not a width: this one rendered a segment
/// 349,899,800% wide in a real reader's email.
#[laravel::test]
async fn a_bar_segment_stays_inside_the_bar_it_sits_in(_app: Application) -> laravel::Result<()> {
    let summary = summary_with(json!({
        "invested": { "contributed": 3_498_998, "value": 1, "gain": -3_498_997, "currency": "EUR" },
    }))
    .await?;

    let report = Report::new(&summary, "en", "en").present(false);
    let rows = report["rows"].as_array().expect("rows");
    assert!(rows.iter().any(|row| row["viz"] == "bar"));
    let widths: Vec<f64> = rows
        .iter()
        .filter_map(|row| row["data"]["segments"].as_array())
        .flatten()
        .filter_map(|segment| segment["width"].as_f64())
        .collect();
    assert!(!widths.is_empty());
    assert!(widths.iter().all(|width| (0.0..=100.0).contains(width)));

    Ok(())
}

/// With two spaces the report says which one it is about.
#[laravel::test]
async fn a_reader_with_two_spaces_is_told_which_one(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let summary = sent_summary_for(None).await?;
    create!(Space::factory() { owner_id: summary.user_id, name: "Household" }).await?;

    send(&app, &summary).await?;

    fake.assert_queued_where::<MonthlySummaryEmail>(|mail| mail.mailable().space_name.is_some());

    Ok(())
}

fn unsubscribe_path(user: &User) -> laravel::Result<String> {
    let url = laravel::url::signed_route(email_unsubscribe::monthly_summary, [("user", user.id.to_string())])?;

    Ok(url.trim_start_matches("http://localhost").to_owned())
}

async fn wants_the_summary(user: &User) -> laravel::Result<bool> {
    let mut user = User::find_or_fail(user.id).await?;
    user.load(User::setting).await?;

    Ok(user.wants_monthly_summary_email())
}

#[laravel::test]
async fn the_signed_link_turns_the_summary_off_without_a_login(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;

    app.get(&unsubscribe_path(&user)?)
        .await
        .assert_ok()
        .assert_see("Monthly summary turned off");

    assert!(!wants_the_summary(&user).await?);

    Ok(())
}

#[laravel::test]
async fn a_one_click_post_is_answered_with_an_empty_200(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;

    let response = app.post(&unsubscribe_path(&user)?).await;

    response.assert_ok();
    assert_eq!(response.text(), "");
    assert!(!wants_the_summary(&user).await?);

    Ok(())
}

#[laravel::test]
async fn an_unsigned_unsubscribe_link_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;

    app.get(format!("/unsubscribe/monthly-summary/{}", user.id))
        .await
        .assert_status(403);

    assert!(wants_the_summary(&user).await?);

    Ok(())
}

/// What the email leaves out lives in full on the report screen.
#[laravel::test]
async fn every_figure_to_do_and_the_analysis_stay_in_the_app_report(app: Application) -> laravel::Result<()> {
    let summary = sent_summary_for(None).await?;
    update!(MonthlySummary::query().filter(MonthlySummary::id.eq(summary.id)) {
        sent_at: Some(laravel::now().timestamp()),
        ai_analysis: Some("Groceries went up 149 €.".to_owned()),
    })
    .await?;

    let response = app
        .get(format!("/summaries/{}", summary.id))
        .acting_as(&owner(&summary).await?)
        .await;
    let page = response.assert_ok().assert_inertia();
    let props = Value::Object(page.page().props.clone());

    assert_eq!(props["analysis"], "Groceries went up 149 €.");
    assert!(
        props["report"]["headline"]
            .as_str()
            .unwrap_or_default()
            .contains("35.5%")
    );
    let texts = |list: &str| -> Vec<String> {
        props["report"][list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["text"].as_str().map(str::to_owned))
            .collect()
    };
    assert!(texts("rows").iter().any(|text| text.contains("160,223.05")));
    assert!(texts("todos").iter().any(|text| text.contains("BBVA")));

    Ok(())
}

/// A summary gone by the time the job runs fails it at once, as PHP's `ModelNotFoundException`
/// does, rather than spending the five tries on it.
#[laravel::test]
async fn a_summary_gone_before_the_send_fails_the_job_without_a_retry(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let summary = sent_summary_for(None).await?;
    let user = owner(&summary).await?;
    MonthlySummary::query()
        .filter(MonthlySummary::id.eq(summary.id))
        .delete()
        .await?;

    app.job(SendMonthlySummaryEmailJob { user, summary })
        .await
        .assert_failed();

    fake.assert_queued_times::<MonthlySummaryEmail>(0);

    Ok(())
}

/// What the reader typed (a goal's name, a space's) reaches the email escaped.
#[laravel::test]
async fn the_readers_own_words_are_escaped(_app: Application) -> laravel::Result<()> {
    let summary = summary_with(json!({
        "has_history": false,
        "goal": { "name": "<b>Trip</b> & co" },
    }))
    .await?;

    let mail = MonthlySummaryEmail::new(
        owner(&summary).await?,
        summary,
        None,
        None,
        false,
        Some("<script>Home</script>".to_owned()),
    )
    .await?;
    let html = rendered(mail).await?;

    assert!(
        html.contains("&lt;b&gt;Trip&lt;&#x2f;b&gt; &amp; co") || html.contains("&lt;b&gt;Trip&lt;/b&gt; &amp; co")
    );
    assert!(!html.contains("<b>Trip</b>"));
    assert!(!html.contains("<script>Home</script>"));

    Ok(())
}

/// The fixture summary with a month of monthly goals (`surfacesSummary()`).
async fn summary_with_monthly_goals(overrides: Value) -> laravel::Result<MonthlySummary> {
    let mut payload = json!({
        "monthly_goals": {
            "total": 2,
            "met": 1,
            "saved": 47_000,
            "target": 50_000,
            "goals": [
                { "name": "Emergency fund", "saved": 32_000, "target": 30_000, "difference": 2_000, "met": true, "streak": 2 },
                { "name": "Japan <trip>", "saved": 15_000, "target": 20_000, "difference": -5_000, "met": false, "streak": 0 },
            ],
        },
    });
    for (section, value) in overrides.as_object().expect("sections") {
        payload[section] = value.clone();
    }

    summary_with(payload).await
}

/// The report's line about monthly savings goals.
fn monthly_goals_line(summary: &MonthlySummary) -> Option<String> {
    Report::new(summary, "en", "en").present(false)["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|row| row["text"].as_str())
        .find(|text| text.contains("monthly savings goals"))
        .map(str::to_owned)
}

#[laravel::test]
async fn the_report_says_how_each_monthly_goal_landed(_app: Application) -> laravel::Result<()> {
    let line = monthly_goals_line(&summary_with_monthly_goals(json!({})).await?).expect("a line");

    for expected in [
        "You met <strong>1</strong> of <strong>2</strong> monthly savings goals",
        "Emergency fund (<strong>+€20.00</strong>)",
        "Japan &lt;trip&gt; (<strong>-€50.00</strong>)",
    ] {
        assert!(line.contains(expected), "{expected}: {line}");
    }

    Ok(())
}

#[laravel::test]
async fn the_report_leaves_monthly_goals_out_of_an_older_summary(_app: Application) -> laravel::Result<()> {
    let without = summary_with_monthly_goals(json!({ "monthly_goals": null })).await?;

    assert_eq!(monthly_goals_line(&without), None);
    assert_eq!(monthly_goals_line(&sent_summary_for(None).await?), None);

    Ok(())
}

#[laravel::test]
async fn the_report_names_the_three_goals_furthest_off_and_counts_the_rest(_app: Application) -> laravel::Result<()> {
    let goals: Vec<Value> = [("A", 1_000), ("B", -9_000), ("C", 0), ("D", -100), ("E", -4_000)]
        .into_iter()
        .map(|(name, difference)| {
            json!({ "name": name, "saved": 0, "target": 0, "difference": difference, "met": difference >= 0, "streak": 0 })
        })
        .collect();
    let summary = summary_with_monthly_goals(json!({
        "monthly_goals": { "total": 5, "met": 2, "saved": 0, "target": 0, "goals": goals },
    }))
    .await?;

    let line = monthly_goals_line(&summary).expect("a line");

    assert!(
        line.contains(
            "B (<strong>-€90.00</strong>), E (<strong>-€40.00</strong>), D (<strong>-€1.00</strong>) and 2 more"
        ),
        "{line}"
    );
    assert!(!line.contains("A ("), "{line}");

    Ok(())
}

#[laravel::test]
async fn the_email_counts_monthly_goals_without_amounts_after_the_other_tiles(
    _app: Application,
) -> laravel::Result<()> {
    let summary = summary_with_monthly_goals(json!({
        "has_history": false,
        "budgets": { "total": 0, "met": 0 },
    }))
    .await?;

    let tiles = kpis(&summary).await?;
    let labels: Vec<&str> = tiles.iter().map(|tile| tile.label.as_str()).collect();
    assert_eq!(labels, ["Trip to Japan", "Monthly savings goals"]);
    assert_eq!((tiles[1].value.as_str(), tiles[1].sub.as_str()), ("1 of 2", "met"));

    let html = rendered(email(&summary, None, false).await?).await?;
    assert!(html.contains("Monthly savings goals"));
    assert!(!html.contains("20.00") && !html.contains("470.00"));

    Ok(())
}

#[laravel::test]
async fn the_email_keeps_three_tiles_when_the_others_fill_them(_app: Application) -> laravel::Result<()> {
    let tiles = kpis(&summary_with_monthly_goals(json!({})).await?).await?;

    assert_eq!(tiles.len(), 3);
    assert!(tiles.iter().all(|tile| tile.label != "Monthly savings goals"));

    Ok(())
}
