use laravel::prelude::*;

use crate::http::handlers::pages;

pub fn routes(route: &mut Router) {
    route.get("/privacy", pages::privacy);

    route.fallback(async || laravel::abort(404));
}
