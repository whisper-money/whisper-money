use laravel::http::middleware::ValidateSignature;
use laravel::prelude::*;

use crate::http::handlers::ses_feedback;

/// `routes/api.php`'s stateless routes, under `/api`. SNS arrives with no session and no CSRF
/// token: the signature in the URL authenticates it, and the handler also checks the topic ARN.
pub fn routes(route: &mut Router) {
    super::api_v1::routes(route);

    route
        .post("/ses/feedback", ses_feedback::store)
        .middleware(ValidateSignature);
}
