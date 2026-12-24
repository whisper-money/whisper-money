//! The AI cohort report and the summary opening the stats reports: `ReportSummarizerTest.php`,
//! `SendAiCohortReportCommandTest.php` and `DiscordReportEmbedLimitsTest.php`. The model is a faked
//! Gemini and Discord a faked webhook: nothing leaves the test.

use crate::support::logs::Logs;
use app::models::{Account, AiConsent, Category, Subscription, Transaction, User};
use app::services::ai::cohort_report::{self, Report, Week};
use app::services::ai::report_summarizer;
use app::services::discord;
use laravel::cache;
use laravel::http::client as http;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

const GEMINI: &str = "gemini.test/*";
const DISCORD: &str = "discord.test/*";
const BASELINE: &str = "report_summary_baseline:test-report";

fn configured() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("AI_SUGGESTIONS_MIN_TRANSACTIONS", "3")
        .with_env("DISCORD_AI_COHORT_WEBHOOK_URL", "https://discord.test/hook")
        .create()
}

fn openai_compatible_without_a_url() -> Application {
    app::testing::configure()
        .with_env("AI_REPORTS_PROVIDER", "openai-compatible")
        .with_env("OPENAI_COMPATIBLE_URL", "")
        .create()
}

fn excluding_staff() -> Application {
    app::testing::configure()
        .with_env("AI_SUGGESTIONS_MIN_TRANSACTIONS", "3")
        .with_env("AI_SUGGESTIONS_REPORT_EXCLUDED_EMAILS", " staff@whisper.test ,")
        .create()
}

fn default_webhook_only() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("DISCORD_WEBHOOK_URL", "https://discord.test/default")
        .create()
}

fn subscriptions_off() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "false")
        .with_env("DISCORD_WEBHOOK_URL", "https://discord.test/default")
        .create()
}

fn reference_now() -> Timestamp {
    "2026-06-17T12:00:00Z".parse().unwrap()
}

fn weeks_ago(weeks: i64) -> Timestamp {
    reference_now() - (weeks * 7 * 24).hours()
}

fn days_after(at: Timestamp, days: i64) -> Timestamp {
    at + (days * 24).hours()
}

/// What Gemini's Interactions API answers when the model writes `text`.
fn written(text: &str) -> http::FakeResponse {
    http::response().json(json!({
        "id": "interaction",
        "status": "completed",
        "steps": [{ "type": "model_output", "content": [{ "type": "text", "text": text }] }],
    }))
}

/// The prompt the model was sent: the JSON the summary is drafted from.
fn prompted(request: &http::Request) -> Value {
    let input = request.data()["input"][0]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();

    serde_json::from_str(&input).unwrap_or(Value::Null)
}

fn the_embed(request: &http::Request) -> Value {
    request.data()["embeds"][0].clone()
}

#[derive(Default)]
struct Cohort {
    email: Option<&'static str>,
    transactions: usize,
    last_active_at: Option<Timestamp>,
    consent_at: Option<Timestamp>,
    subscription: Option<(&'static str, Timestamp)>,
}

/// `cohortUser()`: a user who signed up at `signup` and imported `transactions` the next day.
async fn cohort_user(signup: Timestamp, cohort: Cohort) -> laravel::Result<User> {
    let email = cohort
        .email
        .map_or_else(|| format!("{}@example.test", laravel::str::random(12)), str::to_owned);
    let user = create!(User::factory() {
        email: email,
        created_at: Some(signup),
        last_active_at: cohort.last_active_at,
    })
    .await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    for _ in 0..cohort.transactions {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: Some(category.id),
            created_at: Some(days_after(signup, 1)),
        })
        .await?;
    }
    if let Some(consent_at) = cohort.consent_at {
        create!(AiConsent::factory() { user_id: user.id, accepted_at: consent_at }).await?;
    }
    if let Some((status, at)) = cohort.subscription {
        Subscription::create()
            .user(&user)
            .r#type("default")
            .stripe_id(format!("sub_{}", laravel::str::random(12)))
            .stripe_status(status)
            .stripe_price("price_test")
            .created_at(at)
            .await?;
    }

    Ok(user)
}

fn eligible(transactions: usize) -> Cohort {
    Cohort {
        transactions,
        ..Cohort::default()
    }
}

/// `rowForWeek()`.
fn row_for_week(report: &Report, signup: Timestamp) -> &Week {
    let day = signup.to_zoned_datetime(laravel::time::tz::TimeZone::UTC).date();
    let monday = day.saturating_sub(i64::from(day.weekday().to_monday_zero_offset()).days());
    let iso = monday.iso_week_date();
    let label = format!("{}-W{:02}", iso.year(), iso.week());

    report
        .weeks
        .iter()
        .find(|row| row.week == label)
        .unwrap_or_else(|| panic!("no row for {label}"))
}

async fn summarize(remember: bool) -> Option<String> {
    report_summarizer::summarize(
        "test-report",
        "Test report.",
        &json!({"weeks": [{"week": "2026-W26"}]}),
        remember,
    )
    .await
}

// OpenAiCompatibleProviderTest.php

/// The summariser swallows every failure so a report still posts: the misconfiguration surfaces as
/// no summary and a report, and nothing is sent.
#[laravel::test(app = openai_compatible_without_a_url)]
async fn it_fails_fast_when_an_openai_compatible_endpoint_is_selected_without_a_url(
    _app: Application,
) -> laravel::Result<()> {
    let model = http::fake();
    let logs = Logs::capture();

    assert_eq!(
        report_summarizer::summarize("test-report", "Test report.", &json!([]), true).await,
        None
    );

    model.assert_nothing_sent();
    let reported = logs.reported();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        reported[0]
            .field("message")
            .is_some_and(|message| message.contains("requires a 'url' to be configured")),
        "{reported:?}"
    );

    Ok(())
}

// ReportSummarizerTest.php

#[laravel::test(app = configured)]
async fn it_feeds_the_model_the_previous_run_figures_and_when_they_were_captured(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let gemini = http::fake().with(GEMINI, written("Los registros bajan."));
    let captured_at = "2026-06-10T12:00:00+00:00";
    cache::put(
        BASELINE,
        json!({"captured_at": captured_at, "payload": {"weeks": [{"week": "2026-W25"}]}}),
        1.days(),
    )
    .await?;

    assert_eq!(summarize(true).await.as_deref(), Some("Los registros bajan."));

    gemini.assert_sent(|request| {
        let payload = prompted(request);
        payload["previous"]["weeks"][0]["week"] == "2026-W25"
            && payload["current"]["weeks"][0]["week"] == "2026-W26"
            && payload["previous_captured_at"]
                .as_str()
                .is_some_and(|at| at.starts_with("2026-06-10"))
    });

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_leaves_the_current_figures_as_the_baseline_for_the_next_run(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let _gemini = http::fake().with(GEMINI, written("Resumen."));

    summarize(true).await;

    let baseline = cache::get::<Value>(BASELINE).await?.unwrap_or_default();
    assert_eq!(baseline["payload"], json!({"weeks": [{"week": "2026-W26"}]}));
    assert_eq!(baseline["captured_at"], "2026-06-17T12:00:00+00:00");

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_keeps_the_stored_baseline_when_the_report_is_re_run_the_same_day(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let _gemini = http::fake().with(GEMINI, written("Resumen."));
    let stored = json!({"captured_at": "2026-06-17T08:00:00+00:00", "payload": {"weeks": [{"week": "last-week"}]}});
    cache::put(BASELINE, stored.clone(), 1.days()).await?;

    summarize(true).await;

    assert_eq!(cache::get::<Value>(BASELINE).await?, Some(stored));

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_does_not_touch_the_baseline_on_a_dry_run(_app: Application) -> laravel::Result<()> {
    let _gemini = http::fake().with(GEMINI, written("Resumen."));

    summarize(false).await;

    assert_eq!(cache::get::<Value>(BASELINE).await?, None);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_strips_backticks_so_the_summary_cannot_swallow_the_table_below_it(
    _app: Application,
) -> laravel::Result<()> {
    let _gemini = http::fake().with(GEMINI, written("Los pagos suben ```mucho```."));

    assert_eq!(summarize(true).await.as_deref(), Some("Los pagos suben mucho."));

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_trims_a_runaway_answer(_app: Application) -> laravel::Result<()> {
    let _gemini = http::fake().with(GEMINI, written(&"a".repeat(2000)));

    let summary = summarize(true).await.unwrap_or_default();
    assert_eq!(summary.chars().count(), 900);
    assert!(summary.ends_with('…'));

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_returns_null_for_an_empty_answer(_app: Application) -> laravel::Result<()> {
    let _gemini = http::fake().with(GEMINI, written("   "));

    assert_eq!(summarize(true).await, None);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_returns_null_when_the_provider_rejects_the_request(_app: Application) -> laravel::Result<()> {
    // A bug, reported (which only an HTTP response can assert in Rust); the report still goes out.
    let gemini = http::fake().with(
        GEMINI,
        http::response()
            .status(400)
            .json(json!({"error": {"message": "provider down"}})),
    );

    assert_eq!(summarize(true).await, None);
    gemini.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_returns_null_when_the_provider_is_busy_or_unreachable(_app: Application) -> laravel::Result<()> {
    // Transient, so only logged: one try, never retried in place, as the report has its own schedule.
    let failures: [fn() -> http::FakeHandler; 3] = [
        || http::response().status(503).into(),
        || http::response().status(429).into(),
        http::failed_connection,
    ];
    for failure in failures {
        let gemini = http::fake().with(GEMINI, failure());

        assert_eq!(summarize(true).await, None);
        gemini.assert_sent_count(1);
    }

    Ok(())
}

// SendAiCohortReportCommandTest.php

#[laravel::test(app = configured)]
async fn it_only_counts_users_who_imported_enough_transactions_within_their_first_week(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let signup = weeks_ago(6);
    let active = |days| Cohort {
        last_active_at: Some(days_after(signup, days)),
        ..eligible(3)
    };
    cohort_user(signup, active(20)).await?; // eligible, retained
    cohort_user(signup, active(2)).await?; // eligible, churned early
    cohort_user(
        signup,
        Cohort {
            transactions: 2,
            ..active(20)
        },
    )
    .await?; // fewer than 3
    // Three transactions, but imported on day 10: outside the 7-day window.
    let late = cohort_user(
        signup,
        Cohort {
            transactions: 0,
            ..active(20)
        },
    )
    .await?;
    let account = create!(Account::factory() { user_id: late.id }).await?;
    for _ in 0..3 {
        create!(Transaction::factory() {
            user_id: late.id,
            account_id: account.id,
            created_at: Some(days_after(signup, 10)),
        })
        .await?;
    }

    let report = cohort_report::collect(None).await?;
    let row = row_for_week(&report, signup);

    assert_eq!((row.eligible, row.retained), (2, 1));
    assert_eq!(row.retained_rate, Some(0.5));
    assert!(row.retention_mature);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_counts_trial_starts_within_14_days_and_active_paid_conversions_within_30_days(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let signup = weeks_ago(6);
    let subscribed = |status, days| Cohort {
        subscription: Some((status, days_after(signup, days))),
        ..eligible(3)
    };
    cohort_user(signup, subscribed("trialing", 2)).await?; // a trial, not paid
    cohort_user(signup, subscribed("active", 5)).await?; // both
    cohort_user(signup, subscribed("active", 40)).await?; // outside both windows

    let report = cohort_report::collect(None).await?;
    let row = row_for_week(&report, signup);

    assert_eq!((row.eligible, row.trial, row.paid), (3, 2, 1));
    assert!(row.paid_mature);

    Ok(())
}

#[laravel::test(app = excluding_staff)]
async fn it_derives_the_release_anchor_from_the_first_consent_and_splits_cohorts_pre_post(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let release = weeks_ago(4);
    // The staff account plants the release-anchor consent, and is left out of the figures.
    cohort_user(
        release,
        Cohort {
            email: Some("staff@whisper.test"),
            consent_at: Some(release),
            ..eligible(3)
        },
    )
    .await?;
    let (before, after) = (weeks_ago(6), weeks_ago(2));
    cohort_user(before, eligible(3)).await?;
    cohort_user(after, eligible(3)).await?;

    let report = cohort_report::collect(None).await?;

    assert_eq!(report.release_week.as_deref(), Some("2026-W21"));
    assert_eq!(row_for_week(&report, before).phase, "pre");
    assert_eq!(row_for_week(&report, after).phase, "post");
    assert_eq!(row_for_week(&report, release).eligible, 0);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_marks_cohorts_as_not_mature_until_the_metric_horizon_has_elapsed(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let recent = reference_now() - (3 * 24).hours();
    let mid_aged = weeks_ago(3);
    cohort_user(
        recent,
        Cohort {
            last_active_at: Some(days_after(recent, 1)),
            ..eligible(3)
        },
    )
    .await?;
    cohort_user(
        mid_aged,
        Cohort {
            last_active_at: Some(days_after(mid_aged, 20)),
            ..eligible(3)
        },
    )
    .await?;

    let report = cohort_report::collect(None).await?;

    let recent_row = row_for_week(&report, recent);
    assert!(!recent_row.retention_mature);
    assert_eq!((recent_row.retained_rate, recent_row.paid_rate), (None, None));
    let mid_row = row_for_week(&report, mid_aged);
    assert!(mid_row.retention_mature && mid_row.retained_rate.is_some());
    assert!(!mid_row.paid_mature);
    assert_eq!(mid_row.paid_rate, None);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_flags_weeks_whose_eligible_volume_is_an_outlier_surge(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let surge_week = weeks_ago(5);
    for week in [8, 7, 6] {
        cohort_user(weeks_ago(week), eligible(3)).await?;
    }
    for _ in 0..6 {
        cohort_user(surge_week, eligible(3)).await?;
    }

    let report = cohort_report::collect(None).await?;

    assert!(row_for_week(&report, surge_week).surge);
    assert!(!row_for_week(&report, weeks_ago(8)).surge);

    Ok(())
}

async fn one_retained_cohort() -> laravel::Result<User> {
    cohort_user(
        weeks_ago(6),
        Cohort {
            last_active_at: Some(weeks_ago(3)),
            ..eligible(3)
        },
    )
    .await
}

#[laravel::test(app = configured)]
async fn it_posts_the_cohort_report_embed_to_the_configured_discord_webhook(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let discord = http::fake()
        .with(
            GEMINI,
            written("La retención se mantiene plana frente al mes anterior."),
        )
        .with(DISCORD, http::response().status(204));
    one_retained_cohort().await?;

    app.command("stats:ai-cohort-report").await.assert_successful();

    discord.assert_sent(|request| {
        let embed = the_embed(request);
        request.url() == "https://discord.test/hook"
            && embed["title"]
                .as_str()
                .is_some_and(|title| title.contains("Sugerencias con IA"))
            && embed["description"]
                .as_str()
                .is_some_and(|text| text.contains("Semana") && text.contains("Prueba"))
            && embed["fields"]
                .as_array()
                .is_some_and(|fields| fields.iter().any(|field| field["name"] == "Leyenda"))
    });

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_opens_the_embed_with_the_ai_summary_above_the_table(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let discord = http::fake()
        .with(
            GEMINI,
            written("La cohorte de este mes convierte peor que la anterior."),
        )
        .with(DISCORD, http::response().status(204));
    one_retained_cohort().await?;

    app.command("stats:ai-cohort-report").await.assert_successful();

    discord.assert_sent(|request| {
        the_embed(request)["description"]
            .as_str()
            .is_some_and(|text| text.starts_with("La cohorte de este mes convierte peor que la anterior.\n\n```"))
    });

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_still_posts_the_report_when_the_ai_summary_fails(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let discord = http::fake()
        .with(
            GEMINI,
            http::response()
                .status(400)
                .json(json!({"error": {"message": "provider down"}})),
        )
        .with(DISCORD, http::response().status(204));
    one_retained_cohort().await?;

    app.command("stats:ai-cohort-report").await.assert_successful();

    discord.assert_sent(|request| {
        the_embed(request)["description"]
            .as_str()
            .is_some_and(|text| text.starts_with("```") && text.contains("Semana"))
    });

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_prints_to_the_console_without_posting_when_no_discord_is_set(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let discord = http::fake()
        .with(
            GEMINI,
            written("La retención se mantiene plana frente al mes anterior."),
        )
        .with(DISCORD, http::response().status(204));
    one_retained_cohort().await?;

    app.command("stats:ai-cohort-report --no-discord")
        .await
        .assert_successful()
        .assert_output_contains("La retención se mantiene plana frente al mes anterior.");

    discord.assert_not_sent(|request| request.url().contains("discord.test"));
    // A dry run leaves the next scheduled run's baseline alone.
    assert_eq!(
        cache::get::<Value>("report_summary_baseline:ai-cohort-report").await?,
        None
    );

    Ok(())
}

#[laravel::test(app = default_webhook_only)]
async fn it_falls_back_to_the_default_discord_webhook_when_no_dedicated_one_is_set(
    app: Application,
) -> laravel::Result<()> {
    let discord = http::fake()
        .with(GEMINI, written("Resumen."))
        .with(DISCORD, http::response().status(204));

    app.command("stats:ai-cohort-report").await.assert_successful();

    discord.assert_sent(|request| request.url() == "https://discord.test/default");

    Ok(())
}

#[laravel::test(app = subscriptions_off)]
async fn it_skips_the_report_when_subscriptions_are_disabled(app: Application) -> laravel::Result<()> {
    let outbound = http::fake();

    app.command("stats:ai-cohort-report")
        .await
        .assert_successful()
        .assert_output_contains("Subscriptions are disabled; skipping the AI cohort report.");

    outbound.assert_nothing_sent();

    Ok(())
}

// DiscordReportEmbedLimitsTest.php

fn with_every_report() -> Application {
    app::testing::configure()
        .with_env("GEMINI_API_KEY", "test-key")
        .with_env("GEMINI_URL", "https://gemini.test/v1beta/")
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("AI_SUGGESTIONS_MIN_TRANSACTIONS", "3")
        .with_env("DISCORD_WEBHOOK_URL", "https://discord.test/hook")
        .with_env("DISCORD_AI_COHORT_WEBHOOK_URL", "https://discord.test/hook")
        .with_env("STRIPE_SECRET", "sk_test_reports")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

#[laravel::test(app = with_every_report)]
async fn it_keeps_every_scheduled_report_inside_discords_embed_limits(app: Application) -> laravel::Result<()> {
    app.travel_to(reference_now());
    let discord = http::fake()
        .with(GEMINI, written("Sin cambios relevantes frente al periodo anterior."))
        .with(DISCORD, http::response().status(204))
        .with(
            "api.stripe.com/*",
            http::response().json(json!({ "object": "list", "data": [], "has_more": false })),
        );
    // A release anchor, so the longest copy of every field goes out.
    cohort_user(
        weeks_ago(4),
        Cohort {
            consent_at: Some(weeks_ago(4)),
            ..eligible(3)
        },
    )
    .await?;

    let reports = [
        "stats:daily-report",
        "stats:subscription-funnel",
        "stats:ai-cohort-report",
    ];
    for report in reports {
        app.command(report).await.assert_successful();
    }

    let embeds: Vec<Value> = discord
        .sent()
        .iter()
        .filter(|request| request.url().contains("discord.test"))
        .map(the_embed)
        .collect();
    assert_eq!(embeds.len(), reports.len());
    for (report, embed) in reports.iter().zip(&embeds) {
        assert!(embed["description"].as_str().unwrap_or_default().chars().count() <= 4096);
        let fields = embed["fields"].as_array().expect("the fields");
        assert!(!fields.is_empty(), "{report}");
        for field in fields {
            let value = field["value"].as_str().expect("a value");
            assert!(value.chars().count() <= 1024);
            // A trimmed field means the copy itself has to be shortened.
            assert!(!value.ends_with('…'), "{report}: {} was trimmed", field["name"]);
        }
    }

    Ok(())
}

#[laravel::test]
async fn it_trims_over_long_embed_text_instead_of_letting_discord_reject_the_report(
    _app: Application,
) -> laravel::Result<()> {
    let discord = http::fake().with(DISCORD, http::response().status(204));

    discord::send(
        Some("https://discord.test/hook"),
        "",
        vec![json!({
            "title": "Informe",
            "description": "a".repeat(4106),
            "fields": [
                {"name": "Leyenda", "value": "b".repeat(1034), "inline": false},
                {"name": "Corto", "value": "cabe de sobra", "inline": false},
            ],
        })],
    )
    .await?;

    discord.assert_sent(|request| {
        let embed = the_embed(request);
        let description = embed["description"].as_str().unwrap_or_default();
        let legend = embed["fields"][0]["value"].as_str().unwrap_or_default();
        request.data().get("content").is_none()
            && description.chars().count() == 4096
            && legend.chars().count() == 1024
            && legend.ends_with('…')
            && embed["fields"][1]["value"] == "cabe de sobra"
    });

    Ok(())
}

// DiscordWebhookTest.php

#[laravel::test]
async fn the_discord_webhook_posts_content_and_embeds(_app: Application) -> laravel::Result<()> {
    let outbound = http::fake().with(DISCORD, http::response().status(204));

    discord::send(
        Some("https://discord.test/webhook"),
        "hello",
        vec![json!({ "title": "Test embed" })],
    )
    .await?;

    outbound.assert_sent(|request| {
        request.url() == "https://discord.test/webhook"
            && request.data() == json!({ "content": "hello", "embeds": [{ "title": "Test embed" }] })
    });

    Ok(())
}

#[laravel::test]
async fn the_discord_webhook_omits_empty_embeds_from_the_payload(_app: Application) -> laravel::Result<()> {
    let outbound = http::fake().with(DISCORD, http::response().status(204));

    discord::send(Some("https://discord.test/webhook"), "only content", Vec::new()).await?;

    outbound.assert_sent(|request| request.data() == json!({ "content": "only content" }));

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_fails_when_discord_cannot_be_reached_as_php_does(app: Application) -> laravel::Result<()> {
    // PHP's `Http::post()` throws a `ConnectionException`, so the run fails and is reported; a
    // refused post (any status) is only logged.
    app.travel_to(reference_now());
    let _outbound = http::fake()
        .with(GEMINI, written("Resumen."))
        .with(DISCORD, http::failed_connection());

    app.command("stats:ai-cohort-report").await.assert_failed();

    let _outbound = http::fake()
        .with(GEMINI, written("Resumen."))
        .with(DISCORD, http::response().status(400));

    app.command("stats:ai-cohort-report").await.assert_successful();

    Ok(())
}
