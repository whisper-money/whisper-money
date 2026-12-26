use laravel::http::middleware::{Timeout, ValidateSignature};
use laravel::prelude::*;

use crate::http::handlers::ses_feedback;
use crate::http::middleware::run_to_the_end;

/// `routes/api.php`'s stateless routes, under `/api`. SNS arrives with no session and no CSRF
/// token: the signature in the URL authenticates it, and the handler also checks the topic ARN.
/// The `api` group adds nothing more: PHP's is only `SubstituteBindings`, and each handler here
/// binds its own models.
// @parity middleware:group:api
pub fn routes(route: &mut Router) {
    super::api_v1::routes(route);

    // @parity middleware:alias:signed
    route
        .post("/ses/feedback", ses_feedback::store)
        .middleware(ValidateSignature)
        // As long as it takes, though SNS has hung up: it gives a delivery up within a minute or so, and
        // a backup may lock the tables for longer.
        .middleware(Timeout::none())
        .middleware(run_to_the_end);
}
