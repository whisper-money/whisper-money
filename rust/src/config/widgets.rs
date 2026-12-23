use laravel::config::Section;

use crate::config::php_env::PhpEnv;

/// `config/widgets.php`: how the user widgets the agent writes are compiled and served.
#[derive(Clone, Debug, Section)]
pub struct Widgets {
    /// `widgets.errors.reports_per_minute`: the runtime errors the dashboard may report for one
    /// widget a minute. Only the latest is kept.
    // @parity config:widgets.errors.reports_per_minute
    pub error_reports_per_minute: u32,
    /// `widgets.compiler.bun_binary`: the Bun that validates and compiles a widget's TSX.
    // @parity config:widgets.compiler.bun_binary
    pub bun_binary: String,
    /// `widgets.compiler.timeout`, in seconds: only so a stuck compile can't hold a request.
    // @parity config:widgets.compiler.timeout
    pub compile_timeout: i64,
    /// `widgets.gateway.calls_per_minute`: the internal API calls one user's widgets may make a
    /// minute, apart from the public API's limit.
    // @parity config:widgets.gateway.calls_per_minute
    pub gateway_calls_per_minute: u32,
    /// `widgets.gateway.max_rows`: the most rows a call with `paginate: "all"` reads.
    // @parity config:widgets.gateway.max_rows
    pub gateway_max_rows: u32,
    /// `widgets.renderer.timeout`, in seconds: past it the browser answers with what it has.
    // @parity config:widgets.renderer.timeout
    pub render_timeout: i64,
    /// `widgets.renderer.concurrency`: how many widgets the server draws at once.
    // @parity config:widgets.renderer.concurrency
    pub render_concurrency: u32,
}

impl Widgets {
    /// `config/widgets.php`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        let count = |key, default| env.value(key, default).to_int_as(0, u32::MAX);

        Self {
            error_reports_per_minute: count("WIDGET_ERRORS_PER_MINUTE", "30"),
            bun_binary: env.value("WIDGETS_BUN_BINARY", "bun").to_text(),
            compile_timeout: env.value("WIDGETS_COMPILE_TIMEOUT", "10").to_int(),
            gateway_calls_per_minute: count("WIDGET_GATEWAY_CALLS_PER_MINUTE", "300"),
            gateway_max_rows: count("WIDGET_GATEWAY_MAX_ROWS", "10000"),
            render_timeout: env.value("WIDGETS_RENDER_TIMEOUT", "20").to_int(),
            render_concurrency: count("WIDGETS_RENDER_CONCURRENCY", "3"),
        }
    }
}
