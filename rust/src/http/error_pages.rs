//! The pages PHP answers an error with: the framework's own look different and add the status to
//! their title.

use laravel::errors::Errors;
use laravel::prelude::*;
use laravel::view::{data, view};

use crate::http::middleware::current_language;
use crate::locale::Translations;

/// What each of Laravel's error views says (`Illuminate/Foundation/Exceptions/views`). It has none
/// for the other statuses.
fn title(status: StatusCode) -> Option<&'static str> {
    Some(match status.as_u16() {
        401 => "Unauthorized",
        402 => "Payment Required",
        403 => "Forbidden",
        404 => "Not Found",
        419 => "Page Expired",
        429 => "Too Many Requests",
        500 => "Server Error",
        503 => "Service Unavailable",
        _ => return None,
    })
}

/// Draws the framework's HTML error pages as PHP's, but for the debug page of a server error and
/// the page of a panic, which the framework draws without asking.
pub fn register(errors: &mut Errors, debug: bool) {
    errors.respond(move |response, error, request| {
        let status = response.status();
        let is_page = response
            .headers()
            .get("content-type")
            .and_then(|kind| kind.to_str().ok())
            .is_some_and(|kind| kind.starts_with("text/html"));
        let Some(title) = title(status).filter(|_| is_page && !request.expects_json()) else {
            return response;
        };
        if debug && status.is_server_error() {
            return response;
        }

        // A 403 says why, when whoever refused gave a reason.
        let reason = match status {
            StatusCode::FORBIDDEN => laravel::errors::public_message(error),
            _ => title.to_owned(),
        };
        let translations = Translations::of(&current_language());
        let page = view(
            "rust::errors.minimal",
            data! {
                title => translations.get(title),
                code => status.as_u16(),
                message => translations.get(&reason),
            },
        );
        let Ok(page) = page.render() else {
            return response;
        };

        let mut drawn = (status, page).into_response();
        for (name, value) in response.headers() {
            if name != "content-type" && name != "content-length" {
                drawn.headers_mut().append(name.clone(), value.clone());
            }
        }

        drawn
    });
}
