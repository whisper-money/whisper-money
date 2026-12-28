//! `AutomationRuleController::apply` with `ApplyAutomationRuleRequest` and
//! `RuleApplicationResource`: runs one of the caller's rules over the transactions already in the
//! space, as a preview by default.

use laravel::prelude::*;
use serde_json::{Value, json};

use super::input::{ApiInput, Rule, Validator};
use super::transactions::shown_all;
use super::{owned, space_of};
use crate::http::handlers::boolean_input;
use crate::models::{AutomationRule, User};
use crate::services::automation_rules::applier::{self, RuleApplication};

/// Previews (`dry_run`, the default) or applies the rule over the caller's transactions of the
/// space: inline up to a hundred matches (`200`), in the background past that (`202`).
// @parity route:POST /api/v1/automation-rules/{automation_rule}/apply
// @parity form-request:App\Http\Requests\Api\V1\ApplyAutomationRuleRequest
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let rule = owned(AutomationRule::query(), &user, &space, &id).await?;
    Validator::new(&input)
        .field("dry_run", &[Rule::Sometimes, Rule::Boolean])
        .field("only_uncategorized", &[Rule::Sometimes, Rule::Boolean])
        .refuse_unknown_fields()
        .finish()?;

    let flag = |field: &str| input.get(field).is_none_or(boolean_input);
    let rule = applier::loaded(rule).await?;
    let application = applier::apply_in_space(&rule, space.id, flag("dry_run"), flag("only_uncategorized")).await?;
    let status = if matches!(application, RuleApplication::Queued { .. }) {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };

    Ok((
        status,
        Json(json!({ "data": resource(&rule.rule, application).await? })),
    )
        .into_response())
}

/// `RuleApplicationResource`.
// @parity api-resource:App\Http\Resources\V1\RuleApplicationResource
async fn resource(rule: &AutomationRule, application: RuleApplication) -> laravel::Result<Value> {
    let (status, total, sample, applied, updated) = match application {
        RuleApplication::Preview { total, sample } => ("preview", total, shown_all(&sample).await?, None, None),
        RuleApplication::Done {
            total,
            applied,
            updated,
        } => ("done", total, Vec::new(), Some(applied), Some(updated)),
        RuleApplication::Queued { total } => ("queued", total, Vec::new(), None, None),
    };

    Ok(json!({
        "status": status,
        "automation_rule_id": rule.id,
        "total": total,
        "sample": sample,
        "applied": applied,
        "updated": updated,
    }))
}
