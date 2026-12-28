//! `SpaceController` and `SpaceResource`.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Space, User, model_date};

/// Every space the user can access, personal first, unpaginated: a user belongs to a handful.
// @parity route:GET /api/v1/spaces
pub async fn index(Authenticated(user): Authenticated<User>) -> laravel::Result<Json<Value>> {
    let spaces = user.accessible_spaces().await?;

    Ok(Json(json!({
        "data": spaces.iter().map(|space| resource(space, &user)).collect::<Vec<_>>(),
    })))
}

/// `SpaceResource`.
// @parity api-resource:App\Http\Resources\V1\SpaceResource
fn resource(space: &Space, user: &User) -> Value {
    json!({
        "id": space.id,
        "name": space.name,
        "personal": space.personal,
        "owned": space.owner_id == user.id,
        "created_at": space.created_at.map(model_date::iso8601),
    })
}
