use laravel::config::Section;

use crate::config::php_env::PhpEnv;
use crate::parity;

/// The PHP app's `config/services.php` and `config/ai_categorization.php` values the shared
/// Inertia props and the SES feedback webhook read.
#[derive(Clone, Debug, Section)]
pub struct Services {
    /// `services.enablebanking.enabled`: open banking is offered only with all of its credentials.
    // @parity config:services.enablebanking.enabled
    pub open_banking_enabled: bool,
    /// `ai_categorization.upsell_sample_rate`.
    // @parity config:ai_categorization.upsell_sample_rate
    pub ai_categorization_upsell_rate: i64,
    /// The SNS topic SES publishes bounce and complaint feedback to; the webhook rejects anything
    /// published by another topic.
    // @parity config:services.ses.topic_arn
    pub ses_topic_arn: Option<String>,
    /// `services.discord.webhook_url`: the admin channel the stats reports are posted to.
    // @parity config:services.discord.webhook_url
    pub discord_webhook_url: Option<String>,
    /// `services.discord.ai_cohort_webhook_url`: the AI cohort report's own channel, when it has one.
    // @parity config:services.discord.ai_cohort_webhook_url
    pub discord_ai_cohort_webhook_url: Option<String>,
    /// `services.openai.apps_challenge`: what `/.well-known/openai-apps-challenge` answers.
    pub openai_apps_challenge: Option<String>,
}

impl Services {
    /// `config/services.php` and `ai_categorization.upsell_sample_rate`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        let filled = |key| env.get(key).is_some_and(|value| value.is_filled());

        Self {
            open_banking_enabled: filled("ENABLEBANKING_APP_ID")
                && filled("ENABLEBANKING_PRIVATE_KEY_PATH")
                && filled("ENABLEBANKING_REDIRECT_URL"),
            ai_categorization_upsell_rate: env.value("AI_CATEGORIZATION_UPSELL_SAMPLE_RATE", "40").to_int(),
            ses_topic_arn: optional(env, "AWS_SES_TOPIC_ARN"),
            discord_webhook_url: optional(env, "DISCORD_WEBHOOK_URL"),
            discord_ai_cohort_webhook_url: optional(env, "DISCORD_AI_COHORT_WEBHOOK_URL"),
            openai_apps_challenge: optional(env, "OPENAI_APPS_CHALLENGE"),
        }
    }

    /// The section as the request sees it: with a PHP test's overrides, when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let env = laravel::config().section::<Self>().clone();

        Ok(Self {
            open_banking_enabled: parity::config("services.enablebanking.enabled", || env.open_banking_enabled).await?,
            ai_categorization_upsell_rate: parity::config("ai_categorization.upsell_sample_rate", || {
                env.ai_categorization_upsell_rate
            })
            .await?,
            ses_topic_arn: parity::config("services.ses.topic_arn", || env.ses_topic_arn.clone()).await?,
            discord_webhook_url: parity::config("services.discord.webhook_url", || env.discord_webhook_url.clone())
                .await?,
            discord_ai_cohort_webhook_url: parity::config("services.discord.ai_cohort_webhook_url", || {
                env.discord_ai_cohort_webhook_url.clone()
            })
            .await?,
            openai_apps_challenge: parity::config("services.openai.apps_challenge", || {
                env.openai_apps_challenge.clone()
            })
            .await?,
        })
    }
}

/// `services.enablebanking`: the application Enable Banking knows us by, the key it signs our
/// requests with, and where the bank sends the user back.
#[derive(Clone, Debug, Section)]
pub struct EnableBanking {
    // @parity config:services.enablebanking.app_id
    pub app_id: Option<String>,
    // @parity config:services.enablebanking.private_key_path
    pub private_key_path: Option<String>,
    // @parity config:services.enablebanking.redirect_url
    pub redirect_url: Option<String>,
}

impl EnableBanking {
    /// `services.enablebanking`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        Self {
            app_id: optional(env, "ENABLEBANKING_APP_ID"),
            private_key_path: optional(env, "ENABLEBANKING_PRIVATE_KEY_PATH"),
            redirect_url: optional(env, "ENABLEBANKING_REDIRECT_URL"),
        }
    }

    /// The section as the request sees it: with a PHP test's overrides, when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn current() -> laravel::Result<Self> {
        let env = laravel::config().section::<Self>().clone();

        Ok(Self {
            app_id: parity::config("services.enablebanking.app_id", || env.app_id.clone()).await?,
            private_key_path: parity::config("services.enablebanking.private_key_path", || {
                env.private_key_path.clone()
            })
            .await?,
            redirect_url: parity::config("services.enablebanking.redirect_url", || env.redirect_url.clone()).await?,
        })
    }
}

/// `services.resend`: the key the Resend API knows us by, and the address of that API, which the
/// Resend SDK reads from `RESEND_BASE_URL` and which points at a stand-in when one is set.
#[derive(Clone, Debug, Section)]
pub struct Resend {
    // @parity config:services.resend.key
    pub key: Option<String>,
    pub base_url: Option<String>,
}

impl Resend {
    /// `services.resend.key`, and `RESEND_BASE_URL` as the SDK reads it.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        Self {
            key: optional(env, "RESEND_API_KEY"),
            base_url: optional(env, "RESEND_BASE_URL"),
        }
    }

    /// The key, with a PHP test's override when the test hooks are on; none when it is empty, as
    /// PHP's `! config('services.resend.key')` reads an empty one.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn key() -> laravel::Result<Option<String>> {
        let key: Option<String> = parity::config("services.resend.key", || {
            laravel::config().section::<Self>().key.clone()
        })
        .await?;

        Ok(key.filter(|key| !key.is_empty() && key != "0"))
    }
}

/// `env($key)` where Rust holds a nullable string.
fn optional(env: &PhpEnv, key: &str) -> Option<String> {
    env.get(key).and_then(|value| value.to_optional_text())
}
