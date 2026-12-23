//! Where a client swaps its authorization code, refresh token or own credentials for an access
//! token.

use laravel::http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue, PRAGMA};
use laravel::prelude::*;

use crate::services::oauth::grants;
use crate::services::oauth::parameters::Parameters;

// @parity route:POST /oauth/token
pub async fn store(mut request: Request) -> laravel::Result<Response> {
    let parameters = Parameters::of_body(&mut request).await?;
    let authorization = request.header("authorization");

    match grants::respond(&parameters, authorization).await {
        Ok(issued) => {
            let mut response = Json(issued).into_response();
            let headers = response.headers_mut();
            headers.insert(PRAGMA, HeaderValue::from_static("no-cache"));
            headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=UTF-8"),
            );

            Ok(response)
        }
        Err(failure) => failure.into_response(authorization),
    }
}
