use laravel::config::{Env, Section};

use crate::parity;

/// The PHP app's `config/services.php` and `config/ai_categorization.php` values the shared
/// Inertia props and the SES feedback webhook read.
#[derive(Clone, Debug, Section)]
pub struct Services {
    /// `services.enablebanking.enabled`: open banking is offered only with all of its credentials.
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
        })
    }
}
