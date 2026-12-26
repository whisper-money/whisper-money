use laravel::http::{Next, middleware};
use laravel::prelude::*;

const APPEARANCE: &str = "appearance";
const CHART_COLOR_SCHEME: &str = "chart_color_scheme";

/// The cookies the frontend writes for the theme: left unencrypted (see `src/app.rs`).
pub const APPEARANCE_COOKIE: &str = "appearance";
pub const CHART_COLOR_SCHEME_COOKIE: &str = "chart-color-scheme";

const DEFAULT_APPEARANCE: &str = "system";
/// The palette of a visitor who never picked one.
pub const DEFAULT_CHART_COLOR_SCHEME: &str = "colorful";

/// Hands the root view the theme the visitor picked, from cookies the frontend writes itself
/// (unencrypted, see `src/app.rs`), so the first paint is already in it:
/// `App\Http\Middleware\HandleAppearance`.
#[middleware]
pub async fn handle_appearance(request: Request, next: Next) -> Response {
    laravel::context::add_hidden(
        APPEARANCE,
        request
            .cookie(APPEARANCE_COOKIE)
            .unwrap_or_else(|| DEFAULT_APPEARANCE.to_owned()),
    );
    laravel::context::add_hidden(
        CHART_COLOR_SCHEME,
        request
            .cookie(CHART_COLOR_SCHEME_COOKIE)
            .unwrap_or_else(|| DEFAULT_CHART_COLOR_SCHEME.to_owned()),
    );

    next.run(request).await
}

/// `light`, `dark` or `system`.
pub fn appearance() -> String {
    laravel::context::get_hidden(APPEARANCE).unwrap_or_else(|| DEFAULT_APPEARANCE.to_owned())
}

/// The chart palette the visitor's cookie names, before `localStorage` overrides it.
pub fn chart_color_scheme() -> String {
    laravel::context::get_hidden(CHART_COLOR_SCHEME).unwrap_or_else(|| DEFAULT_CHART_COLOR_SCHEME.to_owned())
}
