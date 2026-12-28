//! What the PHP parity driver needs from the application code itself: which PHP class a Rust type
//! ports, and the PHP config keys a test may change. See "Test hooks" in `README.md`.

use serde::de::DeserializeOwned;

/// A Rust type that ports a PHP class the PHP suite asserts on: a mailable, a notification, a job
/// or an event.
///
/// The `/_test/captured/*` hooks report what the application sent under this name, so a PHP test's
/// `Mail::assertSent(WelcomeMail::class)` matches the Rust `WelcomeMail` that ports it. Register
/// the type in `test_hooks::captured` too.
pub trait PortOf {
    /// The PHP class's fully qualified name, such as `App\Mail\WelcomeMail`.
    const STORED_CLASS: &'static str;
}

/// The PHP config keys the Rust code reads with [`config`]: the only ones `/_test/config` applies.
pub const CONFIG_KEYS: &[&str] = &[
    "achievements.rarity_floor",
    "achievements.rates_from",
    "achievements.streaks_from",
    "ai_categorization.enabled",
    "ai_categorization.pricing",
    "ai_categorization.queue",
    "ai_categorization.recurring_kind_confidence",
    "ai_categorization.upsell_sample_rate",
    "ai_import_mapping.attempts",
    "ai_import_mapping.cache_ttl_days",
    "ai_import_mapping.enabled",
    "ai_import_mapping.free_users_enabled",
    "ai_import_mapping.min_confidence",
    "ai_import_mapping.report_every_minutes",
    "ai_import_mapping.timeout_seconds",
    "ai_monthly_summary.attempts",
    "ai_monthly_summary.enabled",
    "ai_monthly_summary.max_length",
    "ai_monthly_summary.model",
    "ai_monthly_summary.provider",
    "ai_monthly_summary.timeout",
    "ai_suggestions.auto_select_confidence",
    "ai_suggestions.consent_version",
    "ai_suggestions.eligibility_min_transactions",
    "ai_suggestions.min_match_count",
    "ai_suggestions.report.excluded_emails",
    "ai_suggestions.report.weeks",
    "app.admin_email",
    "app.demo.email",
    "app.demo.enabled",
    "app.demo.password",
    "app.name",
    "app.press.email",
    "app.press.password",
    "app.review.email",
    "app.review.password",
    "app.url",
    "auth.password_timeout",
    "auth.passwords.users.expire",
    "auth.passwords.users.throttle",
    "auth.registration_enabled",
    "auth.verification.expire",
    "banking.logo_hosts",
    "banking.transaction_page_budget",
    "cashier.currency",
    "cashier.key",
    "cashier.webhook.secret",
    "cashier.webhook.tolerance",
    "documentation.root",
    "documentation.toc.levels",
    "fortify.features",
    "full_import.enabled",
    "mail.drip_emails_enabled",
    "mail.email_verification_enabled",
    "mail.report_recipients",
    "mcp.authorization_server",
    "monthly_summary.node_binary",
    "services.discord.ai_cohort_webhook_url",
    "services.discord.webhook_url",
    "services.enablebanking.app_id",
    "services.enablebanking.enabled",
    "services.enablebanking.private_key_path",
    "services.enablebanking.redirect_url",
    "services.openai.apps_challenge",
    "services.resend.key",
    "services.ses.topic_arn",
    "services.typesafe.enabled",
    "services.typesafe.key",
    "subscriptions.default_plan",
    "subscriptions.enabled",
    "subscriptions.free_plan_escape_delay_hours",
    "subscriptions.latam_pricing",
    "subscriptions.second_offer",
    "subscriptions.retention_coupon.id",
    "subscriptions.second_offer_coupon.id",
    "subscriptions.tax_rates",
    "widgets.gateway.calls_per_minute",
    "widgets.gateway.max_rows",
];

/// A PHP config key's value as the Rust code should see it: a test's override (sent to
/// `/_test/config`) when the test hooks are on and the test set one, `default` otherwise.
///
/// Read a setting a PHP test may change through this, and list its key in [`CONFIG_KEYS`].
///
/// # Errors
///
/// Fails when the override doesn't deserialize into `T`.
pub async fn config<T: DeserializeOwned>(key: &'static str, default: impl FnOnce() -> T) -> laravel::Result<T> {
    debug_assert!(CONFIG_KEYS.contains(&key), "list `{key}` in `parity::CONFIG_KEYS`");

    #[cfg(feature = "test-hooks")]
    if let Some(value) = laravel::resolve::<crate::test_hooks::TestState>()
        .await
        .ok()
        .and_then(|state| state.config(key))
    {
        return Ok(serde_json::from_value(value)?);
    }

    Ok(default())
}
