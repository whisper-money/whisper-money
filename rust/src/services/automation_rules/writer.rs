//! `App\Services\AutomationRules\AutomationRuleWriter`: creating and editing a rule through
//! `/api/v1/automation-rules` and the rule MCP tools. The conditions arrive checked
//! against [`super::conditions`] and the category and labels already found in the space. A rule
//! always keeps at least one action, a category or labels.
//!
//! Every write touches the rule: its `updated_at` keys the applier's match cache, so a preview
//! never outlives the rule it was made for.

use laravel::model::update;
use laravel::str::Uuid;
use laravel::validation::{Sometimes, invalid};
use serde_json::Value;

use crate::enums::RuleOrigin;
use crate::models::{AutomationRule, Label, Space, User};
use crate::support::php_json;

/// The fields of a write, as sent: on an edit, a missing one is left alone.
#[derive(Default)]
pub struct RuleFields {
    pub title: Option<String>,
    pub priority: Option<i32>,
    pub rules_json: Option<Value>,
    pub action_category_id: Sometimes<Option<Uuid>>,
    pub action_note: Sometimes<Option<String>>,
}

/// `create`: a rule of the user's in the space, with its labels.
///
/// # Errors
///
/// Fails with a `422` for an archived label or a rule with no action, or when it can't be written.
pub async fn create(
    user: &User,
    space: &Space,
    fields: RuleFields,
    label_ids: &[Uuid],
) -> laravel::Result<AutomationRule> {
    refuse_archived_labels(label_ids, &[]).await?;
    let category_id = match fields.action_category_id {
        Sometimes::Present(category_id) => category_id,
        Sometimes::Missing => None,
    };
    if category_id.is_none() && label_ids.is_empty() {
        invalid!(action_category_id => "At least one action is required: pass action_category_id and/or action_label_ids.");
    }

    let mut create = AutomationRule::create()
        .user_id(user.id)
        .space_id(Some(space.id))
        .origin(RuleOrigin::User)
        .title(fields.title.unwrap_or_default())
        .priority(fields.priority.unwrap_or_default())
        .rules_json(
            fields
                .rules_json
                .as_ref()
                .map(stored)
                .transpose()?
                .unwrap_or(Value::Null),
        );
    if let Some(category_id) = category_id {
        create = create.action_category_id(category_id);
    }
    if let Sometimes::Present(note) = fields.action_note {
        create = create.action_note(note);
    }
    let mut rule = create.await?;
    if !label_ids.is_empty() {
        rule.sync_labels(label_ids).await?;
    }

    AutomationRule::find_or_fail(rule.id).await
}

/// `update`: changes only the fields sent; `label_ids`, when sent, replace the rule's labels.
///
/// # Errors
///
/// Fails with a `422` for a newly added archived label or a rule left with no action, or when it
/// can't be written.
pub async fn update(
    rule: &mut AutomationRule,
    fields: RuleFields,
    label_ids: Option<&[Uuid]>,
) -> laravel::Result<AutomationRule> {
    refuse_archived_labels(label_ids.unwrap_or_default(), &rule.label_ids().await?).await?;

    let category_id = match fields.action_category_id {
        Sometimes::Present(category_id) => category_id,
        Sometimes::Missing => rule.action_category_id,
    };
    let label_count = match label_ids {
        Some(label_ids) => label_ids.len(),
        None => rule.labels().get().await?.len(),
    };
    if category_id.is_none() && label_count == 0 {
        invalid!(action_category_id => "An automation rule must keep at least one action: a category or labels.");
    }

    let action_note = match fields.action_note {
        Sometimes::Present(note) => note,
        Sometimes::Missing => rule.action_note.clone(),
    };
    let rules_json = match &fields.rules_json {
        Some(conditions) => stored(conditions)?,
        None => rule.rules_json.clone(),
    };
    update!(rule {
        title: fields.title.unwrap_or_else(|| rule.title.clone()),
        priority: fields.priority.unwrap_or(rule.priority),
        rules_json: rules_json,
        action_category_id: category_id,
        action_note: action_note,
        updated_at: laravel::now().timestamp(),
    })
    .await?;
    if let Some(label_ids) = label_ids {
        rule.sync_labels(label_ids).await?;
    }

    AutomationRule::find_or_fail(rule.id).await
}

/// The conditions as PHP's `json_encode` saves them: `12.0` is stored as `12`.
fn stored(conditions: &Value) -> laravel::Result<Value> {
    Ok(serde_json::from_str(&php_json::encode(conditions))?)
}

/// Soft-deletes the rule, which stamps `updated_at` too, as Eloquent does.
///
/// # Errors
///
/// Fails when the row can't be written.
pub async fn delete(rule: &mut AutomationRule) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    update!(rule {
        deleted_at: now,
        updated_at: now,
    })
    .await
}

/// `ArchivedLabelGuard::ensureAssignable` under `action_label_ids`.
async fn refuse_archived_labels(label_ids: &[Uuid], carried: &[Uuid]) -> laravel::Result<()> {
    if let Some(label) = Label::first_newly_archived(label_ids, carried).await? {
        invalid!(action_label_ids => label.archived_message());
    }

    Ok(())
}
