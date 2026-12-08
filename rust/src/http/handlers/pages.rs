use laravel::inertia::{self, Page};

pub async fn privacy() -> Page {
    inertia::render("privacy", ())
}
