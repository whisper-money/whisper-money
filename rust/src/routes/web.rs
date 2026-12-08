use laravel::prelude::*;

use crate::http::handlers::pages;

pub fn routes(route: &mut Router) {
    // Partial: the page gets only two of the props the PHP app shares with every page.
    // @parity route:GET /privacy partial
    route.get("/privacy", pages::privacy);
    // Partial: the page gets only two of the props the PHP app shares with every page.
    // @parity route:GET /terms partial
    route.get("/terms", pages::terms);

    route.fallback(async || laravel::abort(404));
}
