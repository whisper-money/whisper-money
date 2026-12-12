use laravel::config::Section;

/// `config/monthly_summary.php`: the send window and the runtime that draws the cards.
#[derive(Clone, Debug, Section)]
pub struct MonthlySummary {
    /// `monthly_summary.first_day`: the 3rd, once the 1st-of-month jobs that settle loan and
    /// real-estate balances have run and an overnight bank sync is in.
    // @parity config:monthly_summary.first_day
    #[env("MONTHLY_SUMMARY_FIRST_DAY", default = 3)]
    pub first_day: i8,
    /// `monthly_summary.last_day`: a month still moving by then goes out with whatever is there.
    // @parity config:monthly_summary.last_day
    #[env("MONTHLY_SUMMARY_LAST_DAY", default = 10)]
    pub last_day: i8,
    /// `monthly_summary.send_hour`: the hour, local to each reader, the report goes out at.
    // @parity config:monthly_summary.send_hour
    #[env("MONTHLY_SUMMARY_SEND_HOUR", default = 9)]
    pub send_hour: i8,
    /// `monthly_summary.fallback_timezone`: where a reader with no timezone recorded is taken to be.
    // @parity config:monthly_summary.fallback_timezone
    #[env("MONTHLY_SUMMARY_FALLBACK_TIMEZONE", default = "Europe/Madrid")]
    pub fallback_timezone: String,
    /// `monthly_summary.node_binary`: named after the first thing it drew; the summary and medal
    /// cards share it.
    // @parity config:monthly_summary.node_binary
    #[env("MONTHLY_SUMMARY_NODE_BINARY", default = "bun")]
    pub node_binary: String,
}
