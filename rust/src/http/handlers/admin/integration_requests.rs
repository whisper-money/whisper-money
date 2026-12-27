//! `App\Http\Controllers\Admin\IntegrationRequestController`: every integration request, and the
//! web form of `integration-requests:review` that moves one to a new status.

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, ValidatesRequest};
use serde_json::Value;

use super::rows::{IntegrationRequestRow, integration_request_rows};
use crate::enums::IntegrationRequestStatus;
use crate::http::redirects::back;
use crate::locale::translate;
use crate::models::IntegrationRequest;

/// `UpdateIntegrationRequestStatusRequest`: a status the enum has, and a comment the status may
/// require. The route is already behind the admin gate. The fields are read untyped so a value of
/// the wrong type fails its rule with a 422, as in PHP, rather than failing to decode.
// @parity form-request:App\Http\Requests\UpdateIntegrationRequestStatusRequest
#[laravel::input]
pub struct UpdateStatus {
    status: Option<Value>,
    comment: Option<Value>,
}

impl UpdateStatus {
    /// `$request->enum('status', …)`: the status the input names, if it names one.
    fn status(&self) -> Option<IntegrationRequestStatus> {
        self.status
            .as_ref()
            .and_then(Value::as_str)
            .and_then(IntegrationRequestStatus::try_from_value)
    }
}

impl ValidatesRequest for UpdateStatus {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(true)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let mut comment = Vec::new();
        if self.status().is_some_and(IntegrationRequestStatus::requires_comment) {
            comment.push(Rule::required().message(translate("Tell users why this integration is not doable.")));
        }
        comment.extend([Rule::string(), Rule::max_length(1000)]);

        Ok(rules
            .field(
                "status",
                [
                    Rule::required(),
                    Rule::one_of(IntegrationRequestStatus::ALL.map(IntegrationRequestStatus::value)),
                ],
            )
            .field("comment", comment))
    }
}

/// Every request, whatever its status, most voted first.
// @parity route:GET /admin/integration-requests
// @parity inertia:admin/integration-requests
pub async fn index() -> laravel::Result<Page> {
    let rows = integration_request_rows().get::<IntegrationRequestRow>().await?;

    Ok(inertia::render(
        "admin/integration-requests",
        props! { integrationRequests => rows },
    ))
}

// @parity route:PATCH /admin/integration-requests/{integrationRequest}
pub async fn update(mut integration_request: IntegrationRequest, request: Request) -> laravel::Result<Redirect> {
    let form = request.validate::<UpdateStatus>().await?;
    let status = form
        .status()
        .ok_or_else(|| laravel::Error::msg("validation has checked the status"))?;
    let comment = form.comment.as_ref().and_then(Value::as_str);
    integration_request.review(status, comment).await?;

    Ok(back(&request))
}
