use laravel::config::{Env, Section};

use crate::parity;

/// The PHP app's `config/services.php` and `config/ai_categorization.php` values the shared
/// Inertia props and the SES feedback webhook read.
#[derive(Clone, Debug, Section)]
pub struct Services {
    /// `services.enablebanking.enabled`: open banking is offered only with all of its credentials.
    // @parity config:services.enablebanking.enabled
    #[env(with = open_banking_from_env, default = false)]
    pub open_banking_enabled: bool,
    /// `ai_categorization.upsell_sample_rate`.
    // @parity config:ai_categorization.upsell_sample_rate
    #[env("AI_CATEGORIZATION_UPSELL_SAMPLE_RATE", default = 40)]
    pub ai_categorization_upsell_rate: i64,
    /// The SNS topic SES publishes bounce and complaint feedback to; the webhook rejects anything
    /// published by another topic.
    // @parity config:services.ses.topic_arn
    #[env("AWS_SES_TOPIC_ARN")]
    pub ses_topic_arn: Option<String>,
    /// `services.discord.webhook_url`: the admin channel the stats reports are posted to.
    // @parity config:services.discord.webhook_url
    #[env("DISCORD_WEBHOOK_URL")]
    pub discord_webhook_url: Option<String>,
    /// `services.discord.ai_cohort_webhook_url`: the AI cohort report's own channel, when it has one.
    // @parity config:services.discord.ai_cohort_webhook_url
    #[env("DISCORD_AI_COHORT_WEBHOOK_URL")]
    pub discord_ai_cohort_webhook_url: Option<String>,
    /// `services.openai.apps_challenge`: what `/.well-known/openai-apps-challenge` answers.
    #[env("OPENAI_APPS_CHALLENGE")]
    pub openai_apps_challenge: Option<String>,
}

fn open_banking_from_env(env: &Env) -> Option<bool> {
    Some(
        [
            "ENABLEBANKING_APP_ID",
            "ENABLEBANKING_PRIVATE_KEY_PATH",
            "ENABLEBANKING_REDIRECT_URL",
        ]
        .iter()
        .all(|key| env.get::<String>(key).is_some_and(|value| !value.trim().is_empty())),
    )
}

impl Services {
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
    #[env("ENABLEBANKING_APP_ID")]
    pub app_id: Option<String>,
    // @parity config:services.enablebanking.private_key_path
    #[env("ENABLEBANKING_PRIVATE_KEY_PATH")]
    pub private_key_path: Option<String>,
    // @parity config:services.enablebanking.redirect_url
    #[env("ENABLEBANKING_REDIRECT_URL")]
    pub redirect_url: Option<String>,
}

impl EnableBanking {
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
    #[env("RESEND_API_KEY")]
    pub key: Option<String>,
    #[env("RESEND_BASE_URL")]
    pub base_url: Option<String>,
}

impl Resend {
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
