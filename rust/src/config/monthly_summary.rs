use laravel::config::Section;

use crate::config::php_env::PhpEnv;

/// `config/monthly_summary.php`: the send window and the runtime that draws the cards.
#[derive(Clone, Debug, Section)]
pub struct MonthlySummary {
    /// `monthly_summary.first_day`: the 3rd, once the 1st-of-month jobs that settle loan and
    /// real-estate balances have run and an overnight bank sync is in.
    // @parity config:monthly_summary.first_day
    pub first_day: i8,
    /// `monthly_summary.last_day`: a month still moving by then goes out with whatever is there.
    // @parity config:monthly_summary.last_day
    pub last_day: i8,
    /// `monthly_summary.send_hour`: the hour, local to each reader, the report goes out at.
    // @parity config:monthly_summary.send_hour
    pub send_hour: i8,
    /// `monthly_summary.fallback_timezone`: where a reader with no timezone recorded is taken to be.
    // @parity config:monthly_summary.fallback_timezone
    pub fallback_timezone: String,
    /// `monthly_summary.node_binary`: named after the first thing it drew; the summary and medal
    /// cards share it.
    // @parity config:monthly_summary.node_binary
    pub node_binary: String,
}

impl MonthlySummary {
    /// `config/monthly_summary.php`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        let day = |key, default| env.value(key, default).to_int_as(i8::MIN, i8::MAX);

        Self {
            first_day: day("MONTHLY_SUMMARY_FIRST_DAY", "3"),
            last_day: day("MONTHLY_SUMMARY_LAST_DAY", "10"),
            send_hour: day("MONTHLY_SUMMARY_SEND_HOUR", "9"),
            fallback_timezone: env
                .value("MONTHLY_SUMMARY_FALLBACK_TIMEZONE", "Europe/Madrid")
                .to_text(),
            node_binary: env.value("MONTHLY_SUMMARY_NODE_BINARY", "bun").to_text(),
        }
    }
}
