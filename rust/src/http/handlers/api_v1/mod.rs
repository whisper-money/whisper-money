//! The public API's handlers, `App\Http\Controllers\Api\V1`, with the resources they answer with
//! (`App\Http\Resources\V1`).

pub mod spaces;
#[cfg(feature = "test-hooks")]
pub mod test_routes;
