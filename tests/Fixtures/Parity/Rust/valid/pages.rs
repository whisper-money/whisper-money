// @parity route:GET /privacy
#[laravel::handler]
pub async fn privacy() -> Page {
    inertia::render("privacy", ())
}

//! @parity route:GET /up done
pub async fn health() {}
