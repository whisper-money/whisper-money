use laravel::http::middleware::{Throttle, ValidateSignature};
use laravel::prelude::*;

use crate::http::handlers::auth::{
    email_verification, new_password, password_confirmation, password_reset_link, registration, session,
};
use crate::http::handlers::pages;
use crate::http::middleware::{authenticate, redirect_if_authenticated, throttle_login};

pub fn routes(route: &mut Router) {
    // @parity route:GET /privacy
    route.get("/privacy", pages::privacy);
    // @parity route:GET /terms
    route.get("/terms", pages::terms);

    route.middleware(redirect_if_authenticated).group(|route| {
        route.get("/login", session::create);
        route.post("/login", session::store).middleware(throttle_login);
        route.get("/register", registration::create);
        route.post("/register", registration::store);
        route.get("/forgot-password", password_reset_link::create);
        route.post("/forgot-password", password_reset_link::store);
        route.get("/reset-password/{token}", new_password::create);
        route.post("/reset-password", new_password::store);
    });

    route.middleware(authenticate).group(|route| {
        route.post("/logout", session::destroy);

        route.get("/email/verify", email_verification::notice);
        route
            .get("/email/verify/{id}/{hash}", email_verification::verify)
            .middleware(ValidateSignature)
            .middleware(Throttle::per_minute(6));
        route
            .post("/email/verification-notification", email_verification::store)
            .middleware(Throttle::per_minute(6));

        route.get("/user/confirm-password", password_confirmation::create);
        route.post("/user/confirm-password", password_confirmation::store);
        route.get("/user/confirmed-password-status", password_confirmation::show);
    });

    route
        .get("/verify-email/{id}/{hash}", email_verification::verify_public)
        .middleware(ValidateSignature)
        .middleware(Throttle::per_minute(6));

    route.fallback(async || laravel::abort(404));
}
