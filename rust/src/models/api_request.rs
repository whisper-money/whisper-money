use laravel::db::Condition;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::enums::ApiCredential;
use crate::models::concerns::SoftDeletes;
use crate::models::{User, model_date};

/// A row of `api_requests`: one call to the public API, kept 90 days for the usage stats. It has
/// no `updated_at`: a log line is written once.
#[model]
pub struct ApiRequest {
    pub id: Uuid,
    pub user_id: Uuid,
    pub method: String,
    /// The route name, such as `api.v1.spaces.index`.
    pub endpoint: String,
    pub credential: ApiCredential,
    pub oauth_client_id: Option<String>,
    pub status: u16,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub created_at: Timestamp,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
}

impl ApiRequest {
    /// How long a request is kept.
    pub const KEPT_DAYS: i64 = 90;

    /// The rows `model:prune` deletes: `prunable()`.
    // TODO(E6): the scheduled `model:prune --model=App\Models\ApiRequest`.
    #[must_use]
    pub fn prunable() -> Condition {
        Self::created_at.lt(laravel::now().minus(Self::KEPT_DAYS.days()).timestamp())
    }
}

/// `Database\Factories\ApiRequestFactory`: a successful personal-token call listing spaces.
#[factory(ApiRequest)]
pub struct ApiRequestFactory;

impl ApiRequestFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<ApiRequest> {
        create!(ApiRequest {
            user: User::factory(),
            method: "GET",
            endpoint: "api.v1.spaces.index",
            credential: ApiCredential::PersonalAccessToken,
            status: 200_u16,
        })
    }

    #[must_use]
    pub fn oauth(self, client_id: &str) -> Self {
        let client_id = client_id.to_owned();
        self.state(move |request, _| request.credential(ApiCredential::OAuth).oauth_client_id(&client_id))
    }
}
