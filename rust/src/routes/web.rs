use laravel::prelude::*;

use crate::http::handlers::pages;

pub fn routes(route: &mut Router) {
    // @parity route:GET /privacy
    route.get("/privacy", pages::privacy);
    // @parity route:GET /terms
    route.get("/terms", pages::terms);

    route.fallback(async || laravel::abort(404));
}
