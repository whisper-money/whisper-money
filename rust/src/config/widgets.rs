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
    /// `widgets.gateway.calls_per_minute`: the internal API calls one user's widgets may make a
    /// minute, apart from the public API's limit.
    // @parity config:widgets.gateway.calls_per_minute
    #[env("WIDGET_GATEWAY_CALLS_PER_MINUTE", default = 300)]
    pub gateway_calls_per_minute: u32,
    /// `widgets.gateway.max_rows`: the most rows a call with `paginate: "all"` reads.
    // @parity config:widgets.gateway.max_rows
    #[env("WIDGET_GATEWAY_MAX_ROWS", default = 10_000)]
    pub gateway_max_rows: u32,
    /// `widgets.renderer.timeout`, in seconds: past it the browser answers with what it has.
    // @parity config:widgets.renderer.timeout
    #[env("WIDGETS_RENDER_TIMEOUT", default = 20)]
    pub render_timeout: i64,
    /// `widgets.renderer.concurrency`: how many widgets the server draws at once.
    // @parity config:widgets.renderer.concurrency
    #[env("WIDGETS_RENDER_CONCURRENCY", default = 3)]
    pub render_concurrency: u32,
}
