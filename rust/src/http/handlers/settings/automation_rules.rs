//! `App\Http\Controllers\Settings\AutomationRuleController`: the automation rules settings page,
//! which lists the rules from the shared `automationRules` prop, and the rule form's writes.

use laravel::inertia::{self, Page};
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::http::redirects::back;
use crate::models::concerns::Archivable;
use crate::models::{AutomationRule, AutomationRulePolicy, Category, Label, User};
use crate::rules::integer_input;
use crate::services::transaction_filters::{Checker, Source};

/// What `StoreAutomationRuleRequest` (and `UpdateAutomationRuleRequest`, the same rules) accepted.
/// The conditions stay the JSON text that was sent: PHP's `validated()` doesn't see the decoded
/// copy `passedValidation` merges, so the column keeps the text as a JSON string.
struct RuleForm {
    title: String,
    priority: i32,
    rules_json: String,
    /// `None` when the field wasn't sent, which an edit leaves as it is.
    action_category_id: Option<Option<Uuid>>,
    action_note: Option<Option<String>>,
    action_label_ids: Vec<Uuid>,
}

// @parity form-request:App\Http\Requests\Settings\StoreAutomationRuleRequest
// @parity form-request:App\Http\Requests\Settings\UpdateAutomationRuleRequest
impl RuleForm {
    /// Validates the form; `carried` are the labels the rule applies before an edit, which may stay
    /// although archived.
    async fn check(request: &Request, user: &User, carried: &[Uuid]) -> laravel::Result<Self> {
        let input: Map<String, Value> = request.parse()?;
        let field = |name: &str| input.get(name).filter(|value| is_present(value));
        let mut errors = InvalidInput::new();
        let mut check = Checker::new(&mut errors, Source::Json);

        let title = required(&mut check, "title", field("title")).and_then(|title| {
            let Some(title) = title.as_str() else {
                check.fail("title", "The title field must be a string.".to_owned());
                return None;
            };
            if title.chars().count() > AutomationRule::MAX_TITLE_LENGTH {
                check.fail(
                    "title",
                    "The title field must not be greater than 255 characters.".to_owned(),
                );
            }
            Some(title.to_owned())
        });
        let priority = required(&mut check, "priority", field("priority")).and_then(|priority| {
            let integer = match priority {
                Value::Number(number) => number.as_i64(),
                Value::String(text) => integer_input(text),
                Value::Bool(true) => Some(1),
                _ => None,
            };
            let Some(integer) = integer else {
                check.fail("priority", "The priority field must be an integer.".to_owned());
                return None;
            };
            if integer < 0 {
                check.fail("priority", "The priority field must be at least 0.".to_owned());
            }
            Some(integer)
        });
        let rules_json = Self::conditions(&mut check, field("rules_json"));

        let action_category_id = match input.get("action_category_id") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(id)) => {
                let owned = match id.parse::<Uuid>() {
                    Ok(id) => Category::query()
                        .filter(Category::id.eq(id) & Category::user_id.eq(user.id))
                        .exists()
                        .await?
                        .then_some(id),
                    Err(_) => None,
                };
                if owned.is_none() {
                    check.fail(
                        "action_category_id",
                        "The selected action category id is invalid.".to_owned(),
                    );
                }
                Some(owned)
            }
            Some(_) => {
                check.fail(
                    "action_category_id",
                    "The action category id field must be a string.".to_owned(),
                );
                Some(None)
            }
        };
        let action_note = input
            .get("action_note")
            .map(|note| check.string("action_note", Some(note), None));
        let action_label_ids = Self::labels(&mut check, field("action_label_ids"), user, carried).await?;

        let truthy = |name: &str| input.get(name).is_some_and(is_truthy);
        if !truthy("action_category_id") && !truthy("action_label_ids") {
            check.fail(
                "action_category_id",
                "At least one action (category or labels) must be provided.".to_owned(),
            );
        }

        match (title, priority, rules_json) {
            (Some(title), Some(priority), Some(rules_json)) if errors.is_empty() => Ok(Self {
                title,
                // PHP validates no upper bound, so a priority past the column fails the write: a 500.
                priority: i32::try_from(priority).ok().or_abort(500)?,
                rules_json,
                action_category_id,
                action_note,
                action_label_ids,
            }),
            _ => Err(errors.into()),
        }
    }

    /// `bail|required|json` and a JsonLogic object: JSON text decoding to a non-empty array.
    fn conditions(check: &mut Checker<'_>, value: Option<&Value>) -> Option<String> {
        let value = required(check, "rules_json", value)?;
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(true) => "1".to_owned(),
            _ => {
                check.fail(
                    "rules_json",
                    "The rules json field must be a valid JSON string.".to_owned(),
                );
                return None;
            }
        };
        let Ok(decoded) = serde_json::from_str::<Value>(&text) else {
            check.fail(
                "rules_json",
                "The rules json field must be a valid JSON string.".to_owned(),
            );
            return None;
        };

        let non_empty = match &decoded {
            Value::Array(items) => !items.is_empty(),
            Value::Object(members) => !members.is_empty(),
            _ => false,
        };
        if !non_empty {
            check.fail(
                "rules_json",
                "The rules JSON must be a valid JsonLogic object.".to_owned(),
            );
            return None;
        }

        Some(text)
    }

    /// `nullable|array`, each `required|string|uuid`, one of the user's labels and assignable: an
    /// archived label only stays on a rule that already applies it.
    async fn labels(
        check: &mut Checker<'_>,
        value: Option<&Value>,
        user: &User,
        carried: &[Uuid],
    ) -> laravel::Result<Vec<Uuid>> {
        let Some(items) = check.array("action_label_ids", value) else {
            return Ok(Vec::new());
        };

        let mut ids = Vec::with_capacity(items.len());
        for (index, item) in items.into_iter().enumerate() {
            let field = format!("action_label_ids.{index}");
            if item.as_str().is_some_and(str::is_empty) || item.is_null() {
                check.fail(&field, format!("The {field} field is required."));
                continue;
            }
            let Some(id) = check.uuid(&field, item) else {
                continue;
            };
            let label = Label::query()
                .filter(Label::id.eq(id) & Label::user_id.eq(user.id))
                .first()
                .await?;
            match label {
                None => check.fail(&field, format!("The selected {field} is invalid.")),
                Some(label) if label.is_archived() && !carried.contains(&label.id) => {
                    check.fail(&field, label.archived_message());
                }
                Some(_) => ids.push(id),
            }
        }

        Ok(ids)
    }
}

/// `required`: the value, or the error when it is missing.
fn required<'v>(check: &mut Checker<'_>, field: &str, value: Option<&'v Value>) -> Option<&'v Value> {
    if value.is_none() {
        check.fail(field, format!("The {} field is required.", field.replace('_', " ")));
    }

    value
}

/// What `required` accepts: not `null`, a blank string or an empty list.
fn is_present(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(members) => !members.is_empty(),
        Value::Bool(_) | Value::Number(_) => true,
    }
}

/// PHP's truthiness of a raw input value, which the "at least one action" check reads.
fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(members) => !members.is_empty(),
    }
}

// @parity route:GET /settings/automation-rules
// @parity inertia:settings/automation-rules
pub async fn index() -> Page {
    inertia::render("settings/automation-rules", inertia::props! {})
}

// @parity route:POST /settings/automation-rules
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let form = RuleForm::check(&request, &user, &[]).await?;

    let mut create = AutomationRule::create()
        .user_id(user.id)
        .title(form.title)
        .priority(form.priority)
        .rules_json(Value::String(form.rules_json));
    if let Some(category_id) = form.action_category_id {
        create = create.action_category_id(category_id);
    }
    if let Some(note) = form.action_note {
        create = create.action_note(note);
    }
    let mut rule = create.await?;
    if !form.action_label_ids.is_empty() {
        rule.sync_labels(&form.action_label_ids).await?;
    }

    Ok(saved(&request, rule.id))
}

// @parity route:PATCH /settings/automation-rules/{automationRule}
pub async fn update(
    Authenticated(user): Authenticated<User>,
    mut rule: AutomationRule,
    request: Request,
) -> laravel::Result<Redirect> {
    let form = RuleForm::check(&request, &user, &rule.label_ids().await?).await?;
    user.authorize(AutomationRulePolicy::update, &rule).await?;

    let mut changes = rule
        .update()
        .title(form.title)
        .priority(form.priority)
        .rules_json(Value::String(form.rules_json));
    if let Some(category_id) = form.action_category_id {
        changes = changes.action_category_id(category_id);
    }
    if let Some(note) = form.action_note {
        changes = changes.action_note(note);
    }
    changes.await?;
    rule.sync_labels(&form.action_label_ids).await?;
    update!(rule {
        updated_at: laravel::now().timestamp()
    })
    .await?;

    Ok(saved(&request, rule.id))
}

/// Soft-deletes the rule.
// @parity route:DELETE /settings/automation-rules/{automationRule}
pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    mut rule: AutomationRule,
    request: Request,
) -> laravel::Result<Redirect> {
    user.authorize(AutomationRulePolicy::delete, &rule).await?;

    update!(rule {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    Ok(back(&request))
}

/// Back to the form, flashing which rule was saved and a token that changes on every save, so the
/// page can tell two saves of the same rule apart.
fn saved(request: &Request, rule_id: Uuid) -> Redirect {
    back(request)
        .with("saved_automation_rule_id", rule_id.to_string())
        .with("saved_automation_rule_token", laravel::str::uuid().to_string())
}
