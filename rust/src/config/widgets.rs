use laravel::config::Section;

/// `config/widgets.php`: how the user widgets the agent writes are compiled and served.
#[derive(Clone, Debug, Section)]
pub struct Widgets {
    /// `widgets.errors.reports_per_minute`: the runtime errors the dashboard may report for one
    /// widget a minute. Only the latest is kept.
    // @parity config:widgets.errors.reports_per_minute
    #[env("WIDGET_ERRORS_PER_MINUTE", default = 30)]
    pub error_reports_per_minute: u32,
    /// `widgets.compiler.bun_binary`: the Bun that validates and compiles a widget's TSX.
    // @parity config:widgets.compiler.bun_binary
    #[env("WIDGETS_BUN_BINARY", default = "bun")]
    pub bun_binary: String,
    /// `widgets.compiler.timeout`, in seconds: only so a stuck compile can't hold a request.
    // @parity config:widgets.compiler.timeout
    #[env("WIDGETS_COMPILE_TIMEOUT", default = 10)]
    pub compile_timeout: i64,
}
