//! The throwaway routes `registerApiV1TestRoutes()` (tests/Pest.php) mounts under the real `api-v1`
//! group, for the cross-cutting behaviour no shipped endpoint exercises: write abilities,
//! idempotency and the error shape.

use laravel::prelude::*;
use laravel::validation::Sometimes;
use serde_json::{Value, json};

use crate::models::User;
use crate::space_resolver;

#[laravel::input]
#[validate(authenticated)]
pub struct Echo {
    #[validate(max_length(10))]
    name: Sometimes<String>,
}

#[laravel::query]
pub struct SpaceQuery {
    space: Option<String>,
}

/// `POST /api/v1/_test/echo`: a `201` with the body it got.
pub async fn echo(Valid(input): Valid<Echo>) -> (StatusCode, Json<Value>) {
    let mut data = json!({ "id": laravel::str::uuid() });
    if let Sometimes::Present(name) = input.name {
        data["name"] = json!(name);
    }

    (StatusCode::CREATED, Json(json!({ "data": data })))
}

/// `GET /api/v1/_test/space`: the space the request resolves to.
pub async fn space(
    Authenticated(mut user): Authenticated<User>,
    Query(query): Query<SpaceQuery>,
) -> laravel::Result<Json<Value>> {
    let space = space_resolver::for_api_request(&mut user, query.space.as_deref()).await?;

    Ok(Json(json!({ "data": { "id": space.id } })))
}

/// `GET /api/v1/_test/boom`: a server error.
pub async fn boom() -> laravel::Result<Json<Value>> {
    Err(laravel::Error::msg("secret internals"))
}
