use laravel::inertia::{self, Page};

// Partial: the page translates its text with the `translations` and `locale` props, which Rust doesn't share.
// @parity inertia:privacy partial
pub async fn privacy() -> Page {
    inertia::render("privacy", ())
}

// Partial: the page translates its text with the `translations` and `locale` props, which Rust doesn't share.
// @parity inertia:terms partial
pub async fn terms() -> Page {
    inertia::render("privacy", ())
}
