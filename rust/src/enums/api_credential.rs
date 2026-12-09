use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// What authenticated an API request, stored in `api_requests.credential`.
// @parity enum:App\Enums\ApiCredential
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
pub enum ApiCredential {
    #[serde(rename = "pat")]
    PersonalAccessToken,
    #[serde(rename = "oauth")]
    OAuth,
    #[serde(rename = "dashboard")]
    Dashboard,
}
