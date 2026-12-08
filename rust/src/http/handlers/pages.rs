use laravel::inertia::{self, Page};

// @parity inertia:privacy
pub async fn privacy() -> Page {
    inertia::render("privacy", ())
}
