//! `Api\V1\AutomationRuleController` with `AutomationRuleResource` and its form requests
//! (`ValidatesAutomationRuleWrites`): the caller's own rules in a space, written through
//! [`writer`]. Applying a rule to the transactions already there is
//! [`super::automation_rule_applications`].

use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::cursor::{self, Direction, Order};
use super::input::{ApiInput, Rule, Validator, int_value, text_value, uuid_value};
use super::{Owned, enum_value, in_space, owned, sent_ids, space_of};
use crate::models::concerns::SoftDeletes;
use crate::models::{AutomationRule, Space, User, model_date};
use crate::services::automation_rules::conditions;
use crate::services::automation_rules::writer::{self, RuleFields};
use crate::space_resolver::owned_in_space;

/// `AutomationRuleWriter::MaxPriority`: the largest value the `priority` column holds.
const MAX_PRIORITY: i64 = 2_147_483_647;
/// `AutomationRuleWriter::MaxNoteLength`, the same as a transaction's own notes.
const MAX_NOTE_LENGTH: i64 = 10_000;
/// `AutomationRuleWriter::MaxLabels`.
const MAX_LABELS: i64 = 50;
/// The writer's rules for `action_note`.
pub(crate) const NOTE_RULES: [Rule<'static>; 4] = [
    Rule::Sometimes,
    Rule::Nullable,
    Rule::String,
    Rule::Max(MAX_NOTE_LENGTH),
];
/// The writer's rules for `action_label_ids`.
pub(crate) const LABEL_LIST_RULES: [Rule<'static>; 3] = [Rule::Sometimes, Rule::Array, Rule::Max(MAX_LABELS)];

/// The order rules are evaluated in.
const EVALUATION_ORDER: Order = &[
    ("priority", Direction::Asc),
    ("title", Direction::Asc),
    ("id", Direction::Asc),
];

/// The caller's rules in the space, in the order they are evaluated.
// @parity route:GET /api/v1/automation-rules
pub async fn index(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let query =
        AutomationRule::query().filter(owned_in_space::<AutomationRule>(&user, &space) & AutomationRule::not_deleted());
    let (mut rules, has_more) = cursor::page(&request, "automation_rules", query, EVALUATION_ORDER).await?;
    rules.load(AutomationRule::labels).await?;

    Ok(cursor::answer(rules.iter().map(resource).collect(), has_more))
}

// @parity route:GET /api/v1/automation-rules/{automation_rule}
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;

    answer(owned(AutomationRule::query(), &user, &space, &id).await?).await
}

/// Creates a rule of the user's in the space. It only runs on the transactions created from now on.
// @parity route:POST /api/v1/automation-rules
// @parity form-request:App\Http\Requests\Api\V1\StoreAutomationRuleRequest
pub async fn store(Authenticated(mut user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = read_input(&mut request).await?;
    // The ids are looked up in the space inside their rules, so a bad `space` answers alone once
    // an id is sent to look up there (`ChecksIdsInSpace`).
    let space = if looks_up_ids(&input) {
        Some(space_of(&mut user, &input).await?)
    } else {
        None
    };
    validate(&input, &user, space.as_ref(), true).await?;

    let space = match space {
        Some(space) => space,
        None => space_of(&mut user, &input).await?,
    };
    let rule = writer::create(&user, &space, fields(&input), &label_ids(&input).unwrap_or_default()).await?;

    Ok((StatusCode::CREATED, answer(rule).await?).into_response())
}

/// Changes the fields sent; `conditions` and `action_label_ids` replace the rule's whole set.
// @parity route:PATCH /api/v1/automation-rules/{automation_rule}
// @parity form-request:App\Http\Requests\Api\V1\UpdateAutomationRuleRequest
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = read_input(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let mut rule = owned(AutomationRule::query(), &user, &space, &id).await?;
    validate(&input, &user, Some(&space), false).await?;

    let rule = writer::update(&mut rule, fields(&input), label_ids(&input).as_deref()).await?;

    answer(rule).await
}

/// Deletes (soft-deletes) the rule; what it already categorized or labelled stays.
// @parity route:DELETE /api/v1/automation-rules/{automation_rule}
// @parity form-request:App\Http\Requests\Api\V1\DeleteAutomationRuleRequest
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let mut rule = owned(AutomationRule::query(), &user, &space, &id).await?;
    Validator::new(&input).refuse_unknown_fields().finish()?;

    writer::delete(&mut rule).await?;

    Ok(Json(json!({ "id": rule.id, "deleted": true })))
}

/// The input, with the conditions as sent (`prepareForValidation`): the `TrimStrings` and
/// `ConvertEmptyStringsToNull` middleware would otherwise rewrite the values they compare against.
async fn read_input(request: &mut Request) -> laravel::Result<ApiInput> {
    let mut input = ApiInput::read(request).await?;
    let sent = request
        .content()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Map<String, Value>>(bytes).ok())
        .and_then(|mut body| body.remove("conditions"));
    if let Some(conditions) = sent {
        input.merge("conditions", conditions);
    }

    Ok(input)
}

/// Whether validating the input looks an id up in the request's space: a category sent as a uuid,
/// or a label list with an item its rule reads as text and a uuid among its values.
fn looks_up_ids(input: &ApiInput) -> bool {
    let category = input.get("action_category_id");
    let looks_up_category = category.is_some_and(Value::is_string) && !sent_ids(category).is_empty();
    let label_items: Vec<&Value> = match input.get("action_label_ids") {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(Value::Object(items)) => items.values().collect(),
        _ => Vec::new(),
    };
    let looks_up_labels = label_items.into_iter().any(Value::is_string)
        && !sent_ids(Some(&input.reached("action_label_ids.*"))).is_empty();

    looks_up_category || looks_up_labels
}

/// `ValidatesAutomationRuleWrites::automationRuleFields` over the writer's create (`required`,
/// conditions `present`) or update (`sometimes`) rules, with the ids found among the caller's
/// categories and labels in `space`, then the unknown fields refused.
async fn validate(input: &ApiInput, user: &User, space: Option<&Space>, creating: bool) -> laravel::Result<()> {
    let (categories, labels) = match space {
        Some(space) => (
            Owned::Categories
                .found(user, space, input.get("action_category_id"))
                .await?,
            Owned::Labels
                .found(user, space, Some(&input.reached("action_label_ids.*")))
                .await?,
        ),
        None => (Vec::new(), Vec::new()),
    };
    let category_in_space = in_space(&categories, Owned::Categories.noun());
    let label_in_space = in_space(&labels, Owned::Labels.noun());
    // An empty conditions object is `RuleConditions`' to refuse, not `required`'s.
    let conditions_presence = if creating { Rule::Present } else { Rule::Sometimes };

    let mut validator = Validator::new(input);
    title_and_priority_rules(&mut validator, creating);
    validator
        .field(
            "conditions",
            &[Rule::Bail, conditions_presence, Rule::Check(&valid_conditions)],
        )
        .field(
            "action_category_id",
            &[
                Rule::Sometimes,
                Rule::Nullable,
                Rule::String,
                Rule::Check(&category_in_space),
            ],
        )
        .field("action_label_ids", &LABEL_LIST_RULES)
        .field("action_note", &NOTE_RULES)
        .items(
            "action_label_ids",
            &[
                Rule::String,
                Rule::Distinct { ignore_case: true },
                Rule::Check(&label_in_space),
            ],
        )
        .refuse_unknown_fields()
        .finish()
}

/// The writer's rules for the two fields every rule has.
pub(crate) fn title_and_priority_rules(validator: &mut Validator<'_>, creating: bool) {
    let presence = || if creating { Rule::Required } else { Rule::Sometimes };

    validator
        .field("title", &[presence(), Rule::String, Rule::Max(255)])
        .field(
            "priority",
            &[presence(), Rule::Integer, Rule::Min(0), Rule::Max(MAX_PRIORITY)],
        );
}

/// `RuleConditions::error` as a closure rule, which Laravel skips for blank text.
fn valid_conditions(value: &Value) -> Option<String> {
    if value.as_str().is_some_and(|text| text.trim().is_empty()) {
        return None;
    }

    conditions::error(value, "conditions")
}

/// `ruleAttributes()`: the fields sent, the conditions as `rules_json`.
fn fields(input: &ApiInput) -> RuleFields {
    RuleFields {
        title: input.text("title").map(str::to_owned),
        priority: input.get("priority").map(priority_value),
        rules_json: input.get("conditions").cloned(),
        action_category_id: input.sent("action_category_id", uuid_value),
        action_note: input.sent("action_note", text_value),
    }
}

/// A validated `priority`, as the column holds it.
pub(crate) fn priority_value(priority: &Value) -> i32 {
    i32::try_from(int_value(priority)).unwrap_or_default()
}

/// `labelIds()`: the labels sent, or `None` when the request leaves them alone.
fn label_ids(input: &ApiInput) -> Option<Vec<Uuid>> {
    input
        .has("action_label_ids")
        .then(|| sent_ids(input.get("action_label_ids")))
}

async fn answer(mut rule: AutomationRule) -> laravel::Result<Json<Value>> {
    std::slice::from_mut(&mut rule).load(AutomationRule::labels).await?;

    Ok(Json(json!({ "data": resource(&rule) })))
}

/// `AutomationRuleResource`, from a rule with its labels loaded.
// @parity api-resource:App\Http\Resources\V1\AutomationRuleResource
fn resource(rule: &AutomationRule) -> Value {
    let label_ids: Vec<Uuid> = rule
        .labels
        .try_loaded()
        .unwrap_or_default()
        .iter()
        .map(|label| label.id)
        .collect();

    json!({
        "id": rule.id,
        "space_id": rule.space_id,
        "title": rule.title,
        "priority": rule.priority,
        "conditions": conditions::shown(&rule.rules_json),
        "action_category_id": rule.action_category_id,
        "action_label_ids": label_ids,
        "action_note": rule.action_note,
        "origin": enum_value(rule.origin),
        "created_at": rule.created_at.map(model_date::iso8601),
        "updated_at": rule.updated_at.map(model_date::iso8601),
    })
}
