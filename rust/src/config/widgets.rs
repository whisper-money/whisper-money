use laravel::config::Section;

/// `config/widgets.php`: how the user widgets the agent writes are served.
#[derive(Clone, Debug, Section)]
pub struct Widgets {
    /// `widgets.errors.reports_per_minute`: the runtime errors the dashboard may report for one
    /// widget a minute. Only the latest is kept.
    // @parity config:widgets.errors.reports_per_minute
    #[env("WIDGET_ERRORS_PER_MINUTE", default = 30)]
    pub error_reports_per_minute: u32,
}
