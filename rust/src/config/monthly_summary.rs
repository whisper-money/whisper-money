use laravel::config::Section;

/// `config/monthly_summary.php`, so far the one key the shareable cards need: the JavaScript
/// runtime that drives headless Chromium.
#[derive(Clone, Debug, Section)]
pub struct MonthlySummary {
    /// `monthly_summary.node_binary`: named after the first thing it drew; the summary and medal
    /// cards share it.
    // @parity config:monthly_summary.node_binary
    #[env("MONTHLY_SUMMARY_NODE_BINARY", default = "bun")]
    pub node_binary: String,
}
