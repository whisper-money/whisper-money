use laravel::inertia::{self, Page};

// @parity inertia:privacy
pub async fn privacy() -> Page {
    inertia::render("privacy", ())
}

// @parity inertia:terms
pub async fn terms() -> Page {
    inertia::render("terms", ())
}
