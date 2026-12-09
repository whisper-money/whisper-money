use laravel::prelude::*;

use crate::http::handlers::{auth, pages};
use crate::http::middleware::{authenticate, redirect_if_authenticated, throttle_login};

pub fn routes(route: &mut Router) {
    // @parity route:GET /privacy
    route.get("/privacy", pages::privacy);
    // @parity route:GET /terms
    route.get("/terms", pages::terms);

    route.middleware(redirect_if_authenticated).group(|route| {
        route.get("/login", auth::session::create);
        route.post("/login", auth::session::store).middleware(throttle_login);
        route.get("/register", auth::registration::create);
        route.post("/register", auth::registration::store);
    });

    route.middleware(authenticate).group(|route| {
        route.post("/logout", auth::session::destroy);
    });

    route.fallback(async || laravel::abort(404));
}
