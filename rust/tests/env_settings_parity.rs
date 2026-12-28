//! The settings read from the random environments of `fixtures/env-settings.json`, against what it
//! recorded.

use std::collections::HashMap;

use app::config::accounts::Accounts;
use app::config::achievements::Achievements;
use app::config::ai::{AiCategorization, AiProviders, AiReports, AiSuggestions, TypeSafe};
use app::config::ai_import_mapping::AiImportMapping;
use app::config::ai_monthly_summary::AiMonthlySummary;
use app::config::assets::Assets;
use app::config::cashier::Cashier;
use app::config::env_values::{EnvValues, apply_app, apply_session_cookie};
use app::config::full_import::FullImport;
use app::config::mail::{
    DripEmails, DripFrom, NewsletterSenders, ReportRecipients, configure_ses, delivery, resend_key, sender, smtp,
};
use app::config::monthly_summary::MonthlySummary;
use app::config::oauth::OAuth;
use app::config::passwords::PasswordTimeout;
use app::config::proxies::{Proxies, TrustedProxies};
use app::config::registration::Registration;
use app::config::sentry::Sentry;
use app::config::services::{EnableBanking, Resend, Services};
use app::config::subscriptions::Subscriptions;
use app::config::widgets::Widgets;
use laravel::config::Env;
use laravel::config::app::App;
use laravel::config::mail::Ses;
use laravel::config::session::Session;
use laravel::cookie::SameSite;
use laravel::testing::prelude::*;
use serde_json::{Map, Value, json};

const FIXTURE: &str = include_str!("fixtures/env-settings.json");

/// The settings kept in narrower integers than the recorded ones, clamped to their bounds: a value
/// outside them (a negative count, a day past 127) means as little to the app as the bound.
const CLAMPED: [(&str, i64, i64); 9] = [
    ("mail.mailers.smtp.port", 0, u16::MAX as i64),
    ("achievements.rarity_floor", 0, i64::MAX),
    ("monthly_summary.first_day", i8::MIN as i64, i8::MAX as i64),
    ("monthly_summary.last_day", i8::MIN as i64, i8::MAX as i64),
    ("monthly_summary.send_hour", i8::MIN as i64, i8::MAX as i64),
    ("widgets.gateway.calls_per_minute", 0, u32::MAX as i64),
    ("widgets.gateway.max_rows", 0, u32::MAX as i64),
    ("widgets.errors.reports_per_minute", 0, u32::MAX as i64),
    ("widgets.renderer.concurrency", 0, u32::MAX as i64),
];

#[test]
fn settings_read_the_environment_as_recorded() {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let defaults = fixture["defaults"].as_object().unwrap();
    let mut mismatches = Vec::new();
    let mut compared = 0;

    let cases = fixture["cases"].as_array().unwrap();
    let unset = json!({ "vars": {}, "settings": {} });
    for case in std::iter::once(&unset).chain(cases) {
        let vars: HashMap<String, String> = serde_json::from_value(case["vars"].clone()).unwrap();
        let ours = settings(&EnvValues::from_vars(vars));
        assert_eq!(ours.len(), defaults.len(), "every recorded setting is compared");

        for (key, default) in defaults {
            let theirs = clamped(key, case["settings"].get(key).unwrap_or(default));
            if !same(&ours[key], &theirs) {
                mismatches.push(format!(
                    "{key} with {}: recorded {theirs}, actual {}",
                    case["vars"], ours[key]
                ));
            }
            compared += 1;
        }
    }

    assert!(cases.len() >= 300, "{} cases", cases.len());
    assert!(
        mismatches.is_empty(),
        "{} of {compared} differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

fn app_with_loosely_typed_values() -> Application {
    app::testing::configure()
        .with_env("DEMO_ENABLED", "off")
        .with_env("REGISTRATION_ENABLED", "no")
        .with_env("AI_CATEGORIZATION_RETRY_DELAY", "abc")
        .with_env("SESSION_SECURE_COOKIE", "off")
        .with_env("SUBSCRIPTIONS_ENABLED", "abc")
        .with_env("STRIPE_WEBHOOK_TOLERANCE", "abc")
        .with_env("SENTRY_SAMPLE_RATE", "abc")
        .create()
}

/// The app starts with values the framework would refuse or read otherwise, and keeps the meaning
/// existing environment files gave them: `off`, `no` or `abc` turns a switch on, and `abc` is 0
/// where a number goes.
#[laravel::test(app = app_with_loosely_typed_values)]
async fn the_app_reads_its_environment_loosely(_app: Application) -> laravel::Result<()> {
    let config = laravel::config();

    assert!(config.section::<Accounts>().demo_enabled);
    assert!(config.section::<Registration>().enabled);
    assert_eq!(config.section::<AiCategorization>().retry_delay, 0);
    assert_eq!(config.session.secure, Some(true));
    assert!(config.section::<Subscriptions>().enabled);
    assert_eq!(config.section::<Cashier>().webhook_tolerance, 0);
    assert!(config.section::<Sentry>().sample_rate.abs() < f32::EPSILON);
    Ok(())
}

fn clamped(key: &str, value: &Value) -> Value {
    match (CLAMPED.iter().find(|(name, ..)| *name == key), value.as_i64()) {
        (Some((_, min, max)), Some(number)) => json!(number.clamp(*min, *max)),
        _ => value.clone(),
    }
}

/// Equal, numbers by value: the recording writes a whole float as `100.0` and Rust an integer as
/// `100`.
fn same(ours: &Value, theirs: &Value) -> bool {
    match (ours.as_f64(), theirs.as_f64()) {
        (Some(ours), Some(theirs)) => ours == theirs,
        _ => ours == theirs,
    }
}

fn settings(env: &EnvValues) -> Map<String, Value> {
    let accounts = Accounts::from_env_values(env);
    let subscriptions = Subscriptions::from_env_values(env);
    let cashier = Cashier::from_env_values(env);
    let oauth = OAuth::from_env_values(env);
    let sentry = Sentry::from_env_values(env);
    let smtp = smtp(env);
    let mut ses = Ses::new();
    configure_ses(&mut ses, env);
    let achievements = Achievements::from_env_values(env);
    let categorization = AiCategorization::from_env_values(env);
    let suggestions = AiSuggestions::from_env_values(env);
    let reports = AiReports::from_env_values(env);
    let providers = AiProviders::from_env_values(env);
    let typesafe = TypeSafe::from_env_values(env);
    let import_mapping = AiImportMapping::from_env_values(env);
    let monthly_analysis = AiMonthlySummary::from_env_values(env);
    let monthly = MonthlySummary::from_env_values(env);
    let widgets = Widgets::from_env_values(env);
    let drip_from = DripFrom::from_env_values(env);
    let newsletter = NewsletterSenders::from_env_values(env);
    let registration = Registration::from_env_values(env);
    let services = Services::from_env_values(env);
    let banking = EnableBanking::from_env_values(env);
    let (from_address, from_name) = sender(env);
    let mut app = App::from_env(&Env::default());
    apply_app(&mut app, env);
    let mut session = Session::from_env(&Env::default());
    apply_session_cookie(&mut session, env);

    let same_site = match session.same_site {
        SameSite::Lax => "lax",
        SameSite::Strict => "strict",
        SameSite::None => "none",
    };

    [
        ("app.name", json!(app.name)),
        ("app.url", json!(app.url)),
        ("app.asset_url", json!(Assets::from_env_values(env).url)),
        ("app.admin_email", json!(accounts.admin_emails)),
        ("app.demo.enabled", json!(accounts.demo_enabled)),
        ("app.demo.email", json!(accounts.demo_email)),
        ("app.demo.password", json!(accounts.demo_password)),
        ("app.press.email", json!(accounts.press_email)),
        ("app.press.password", json!(accounts.press_password)),
        ("app.review.email", json!(accounts.review_email)),
        ("app.review.password", json!(accounts.review_password)),
        ("achievements.streaks_from", json!(achievements.streaks_from)),
        ("achievements.rates_from", json!(achievements.rates_from)),
        ("achievements.rarity_floor", json!(achievements.rarity_floor)),
        ("ai_categorization.enabled", json!(categorization.enabled)),
        ("ai_categorization.provider", json!(categorization.provider)),
        ("ai_categorization.model", json!(categorization.model)),
        ("ai_categorization.jev_ratio", json!(categorization.jev_ratio)),
        (
            "ai_categorization.jev_unambiguous_threshold",
            json!(categorization.jev_unambiguous_threshold),
        ),
        (
            "ai_categorization.label_confidence",
            json!(categorization.label_confidence),
        ),
        (
            "ai_categorization.rule_confidence",
            json!(categorization.rule_confidence),
        ),
        (
            "ai_categorization.recurring_kind_confidence",
            json!(categorization.recurring_kind_confidence),
        ),
        (
            "ai_categorization.group_batch_size",
            json!(categorization.group_batch_size),
        ),
        ("ai_categorization.queue", json!(categorization.queue)),
        ("ai_categorization.retry_delay", json!(categorization.retry_delay)),
        (
            "ai_categorization.upsell_sample_rate",
            json!(services.ai_categorization_upsell_rate),
        ),
        ("ai_suggestions.provider", json!(suggestions.provider)),
        ("ai_suggestions.model", json!(suggestions.model)),
        ("ai_suggestions.min_group_count", json!(suggestions.min_group_count)),
        ("ai_suggestions.max_groups_sent", json!(suggestions.max_groups_sent)),
        ("ai_suggestions.group_batch_size", json!(suggestions.group_batch_size)),
        (
            "ai_suggestions.noise_token_fraction",
            json!(suggestions.noise_token_fraction),
        ),
        ("ai_suggestions.confidence_floor", json!(suggestions.confidence_floor)),
        (
            "ai_suggestions.auto_select_confidence",
            json!(suggestions.auto_select_confidence),
        ),
        (
            "ai_suggestions.overbroad_fraction",
            json!(suggestions.overbroad_fraction),
        ),
        ("ai_suggestions.min_match_count", json!(suggestions.min_match_count)),
        (
            "ai_suggestions.eligibility_min_transactions",
            json!(suggestions.eligibility_min_transactions),
        ),
        ("ai_suggestions.throttle_days", json!(suggestions.throttle_days)),
        ("ai_suggestions.consent_version", json!(suggestions.consent_version)),
        ("ai_suggestions.report.weeks", json!(suggestions.report_weeks)),
        (
            "ai_suggestions.report.excluded_emails",
            json!(suggestions.report_excluded_emails),
        ),
        ("ai_reports.provider", json!(reports.provider)),
        ("ai_reports.model", json!(reports.model)),
        ("ai_reports.timeout", json!(reports.timeout)),
        ("ai.providers.gemini.key", json!(providers.gemini_key)),
        ("ai.providers.gemini.url", json!(providers.gemini_url)),
        ("ai.providers.ollama.key", json!(providers.ollama_key)),
        ("ai.providers.ollama.url", json!(providers.ollama_url)),
        (
            "ai.providers.openai-compatible.key",
            json!(providers.openai_compatible_key),
        ),
        (
            "ai.providers.openai-compatible.url",
            json!(providers.openai_compatible_url),
        ),
        ("services.typesafe.key", json!(typesafe.key)),
        ("services.typesafe.model", json!(typesafe.model)),
        ("services.typesafe.concurrency", json!(typesafe.concurrency)),
        ("services.typesafe.enabled", json!(typesafe.has_key)),
        ("ai_import_mapping.enabled", json!(import_mapping.enabled)),
        (
            "ai_import_mapping.free_users_enabled",
            json!(import_mapping.free_users_enabled),
        ),
        ("ai_import_mapping.min_confidence", json!(import_mapping.min_confidence)),
        ("ai_import_mapping.attempts", json!(import_mapping.attempts)),
        (
            "ai_import_mapping.timeout_seconds",
            json!(import_mapping.timeout_seconds),
        ),
        (
            "ai_import_mapping.report_every_minutes",
            json!(import_mapping.report_every_minutes),
        ),
        ("ai_import_mapping.cache_ttl_days", json!(import_mapping.cache_ttl_days)),
        ("ai_monthly_summary.enabled", json!(monthly_analysis.enabled)),
        ("ai_monthly_summary.provider", json!(monthly_analysis.provider)),
        ("ai_monthly_summary.model", json!(monthly_analysis.model)),
        ("ai_monthly_summary.timeout", json!(monthly_analysis.timeout)),
        ("ai_monthly_summary.attempts", json!(monthly_analysis.attempts)),
        ("ai_monthly_summary.max_length", json!(monthly_analysis.max_length)),
        ("full_import.enabled", json!(FullImport::from_env_values(env).enabled)),
        ("monthly_summary.first_day", json!(monthly.first_day)),
        ("monthly_summary.last_day", json!(monthly.last_day)),
        ("monthly_summary.send_hour", json!(monthly.send_hour)),
        ("monthly_summary.fallback_timezone", json!(monthly.fallback_timezone)),
        ("monthly_summary.node_binary", json!(monthly.node_binary)),
        (
            "widgets.gateway.calls_per_minute",
            json!(widgets.gateway_calls_per_minute),
        ),
        ("widgets.gateway.max_rows", json!(widgets.gateway_max_rows)),
        (
            "widgets.errors.reports_per_minute",
            json!(widgets.error_reports_per_minute),
        ),
        ("widgets.compiler.bun_binary", json!(widgets.bun_binary)),
        ("widgets.compiler.timeout", json!(widgets.compile_timeout)),
        ("widgets.renderer.timeout", json!(widgets.render_timeout)),
        ("widgets.renderer.concurrency", json!(widgets.render_concurrency)),
        ("mail.from.address", json!(from_address)),
        ("mail.from.name", json!(from_name)),
        ("mail.drip_from.address", json!(drip_from.address)),
        ("mail.drip_from.name", json!(drip_from.name)),
        (
            "mail.drip_emails_enabled",
            json!(DripEmails::from_env_values(env).enabled),
        ),
        (
            "mail.report_recipients",
            json!(ReportRecipients::from_env_values(env).recipients),
        ),
        ("mail.email_verification_enabled", json!(registration.verifies_email)),
        ("mail.newsletter_senders.hi.address", json!(newsletter.hi_address)),
        ("mail.newsletter_senders.hi.name", json!(newsletter.hi_name)),
        (
            "mail.newsletter_senders.no_reply.address",
            json!(newsletter.no_reply_address),
        ),
        ("mail.newsletter_senders.no_reply.name", json!(newsletter.no_reply_name)),
        (
            "mail.newsletter_senders.victor.address",
            json!(newsletter.victor_address),
        ),
        ("mail.newsletter_senders.victor.name", json!(newsletter.victor_name)),
        (
            "mail.newsletter_senders.alvaro.address",
            json!(newsletter.alvaro_address),
        ),
        ("mail.newsletter_senders.alvaro.name", json!(newsletter.alvaro_name)),
        ("auth.registration_enabled", json!(registration.enabled)),
        (
            "auth.password_timeout",
            json!(PasswordTimeout::from_env_values(env).seconds),
        ),
        ("services.enablebanking.app_id", json!(banking.app_id)),
        (
            "services.enablebanking.private_key_path",
            json!(banking.private_key_path),
        ),
        ("services.enablebanking.redirect_url", json!(banking.redirect_url)),
        ("services.enablebanking.enabled", json!(services.open_banking_enabled)),
        ("services.ses.topic_arn", json!(services.ses_topic_arn)),
        ("services.discord.webhook_url", json!(services.discord_webhook_url)),
        (
            "services.discord.ai_cohort_webhook_url",
            json!(services.discord_ai_cohort_webhook_url),
        ),
        ("services.openai.apps_challenge", json!(services.openai_apps_challenge)),
        ("services.resend.key", json!(Resend::from_env_values(env).key)),
        ("session.domain", json!(session.domain)),
        ("session.secure", json!(session.secure)),
        ("session.same_site", json!(same_site)),
        ("subscriptions.enabled", subscriptions.enabled_as_set.clone()),
        ("subscriptions.enabled.truth", json!(subscriptions.enabled)),
        ("subscriptions.latam_pricing", json!(subscriptions.latam_pricing)),
        ("subscriptions.default_plan", json!(subscriptions.default_plan)),
        ("subscriptions.promo.enabled", subscriptions.promo_enabled.clone()),
        ("subscriptions.second_offer", json!(subscriptions.second_offer)),
        (
            "subscriptions.second_offer_coupon.id",
            json!(subscriptions.second_offer_coupon),
        ),
        (
            "subscriptions.retention_coupon.id",
            json!(subscriptions.retention_coupon),
        ),
        (
            "subscriptions.free_plan_escape_delay_hours",
            json!(subscriptions.free_plan_escape_delay_hours),
        ),
        ("subscriptions.tax_rates", json!(subscriptions.tax_rates)),
        ("subscriptions.products.pro", json!(subscriptions.pro_product)),
        ("cashier.currency", json!(subscriptions.currency)),
        ("cashier.currency_locale", json!(cashier.currency_locale)),
        ("cashier.key", json!(cashier.key)),
        ("cashier.secret", json!(cashier.secret)),
        ("cashier.webhook.secret", json!(cashier.webhook_secret)),
        ("cashier.webhook.tolerance", json!(cashier.webhook_tolerance)),
        ("passport.public_key", json!(oauth.public_key)),
        ("passport.private_key", json!(oauth.private_key)),
        ("mcp.authorization_server", json!(oauth.authorization_server)),
        (
            "trusted_proxies",
            match Proxies::from_env_values(env).trusted {
                TrustedProxies::Calling => json!("*"),
                TrustedProxies::Listed(proxies) => json!(proxies),
            },
        ),
        ("sentry.dsn", json!(sentry.dsn.map(|dsn| dsn.to_string()))),
        ("sentry.release", json!(sentry.release)),
        ("sentry.environment", json!(sentry.environment)),
        ("sentry.sample_rate", json!(sentry.sample_rate)),
        ("sentry.traces_sample_rate", json!(sentry.traces_sample_rate)),
        ("sentry.enable_logs", json!(sentry.enable_logs)),
        ("mail.default", json!(delivery(env))),
        ("mail.mailers.resend.key", json!(resend_key(env))),
        ("mail.mailers.smtp.scheme", json!(smtp.scheme)),
        ("mail.mailers.smtp.host", json!(smtp.host)),
        ("mail.mailers.smtp.port", json!(smtp.port)),
        ("mail.mailers.smtp.username", json!(smtp.username)),
        ("mail.mailers.smtp.password", json!(smtp.password)),
        ("mail.mailers.smtp.local_domain", json!(smtp.local_domain)),
        ("services.ses.region", json!(ses.region)),
        (
            "services.ses.credentials",
            json!(ses.credentials.map(|credentials| json!({
                "key": credentials.key,
                "secret": credentials.secret,
                "token": credentials.token,
            }))),
        ),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect()
}
