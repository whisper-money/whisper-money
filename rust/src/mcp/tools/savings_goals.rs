//! The tools that write savings goals. Archiving and deleting one happen in the app.

use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::planning::shown_savings_goal;
use crate::enums::SavingsGoalKind;
use crate::http::handlers::api_v1::input::{Rule, Validator, is_empty, php_string};
use crate::http::handlers::api_v1::savings_goals::{
    AUTO_TAG, KINDS, MONTHLY_FIELDS, ONE_OFF_FIELDS, TARGET_TYPES, amount_limit_messages, feed_refusal, goal_changes,
    monthly_target_rules, name_taken, name_unique_message, new_goal, one_off_target_rules, other_kind_messages,
    prohibit, sent_kind,
};
use crate::mcp::tool::{DESTRUCTIVE, Tool, ToolCall, WRITE, refused};
use crate::models::concerns::Archivable;
use crate::models::{Account, SavingsGoal, Space, User};
use crate::rules::laravel_uuid;
use crate::services::savings_goals;

// @parity mcp:tool:create_savings_goal
pub static CREATE_SAVINGS_GOAL: Tool = Tool {
    name: "create_savings_goal",
    description: "Create a savings goal: one-off (a total, optionally by a date) or monthly (an amount or share of income each month). Monthly can auto-tag a savings account's past and future transfers.",
    arguments: || {
        json!({
            "name": { "type": "string", "description": "Goal name. It also names the label its contributions are tagged with, so it must not clash with an existing label." },
            "kind": { "type": "string", "enum": KINDS, "description": "\"one_off\" to reach a total once, \"monthly\" to save towards a target every calendar month. Fixed once created." },
            "target_amount": { "type": "integer", "description": "One-off only, required: the total to reach, in the user currency's minor units." },
            "initial_amount": { "type": "integer", "description": "One-off only: what is already saved towards it, in minor units." },
            "target_date": { "type": "string", "description": "One-off only: date to reach the total by, YYYY-MM-DD, in the future." },
            "monthly_target_type": { "type": "string", "enum": TARGET_TYPES, "description": "Monthly only, required: \"amount\" for a fixed sum each month, \"income_rate\" for a share of the average income of the 3 previous complete months." },
            "monthly_target_amount": { "type": "integer", "description": "Monthly with \"amount\": the sum to save each month, in minor units." },
            "monthly_target_rate": { "type": "number", "description": "Monthly with \"income_rate\": the percentage of income to save each month, above 0 and up to 100, two decimals at most." },
            "notify_on_month_end_reminder": { "type": "boolean", "description": "Monthly only: email a reminder 5 days before month end while the month is short of its target. Defaults to the user's setting." },
            "auto_tag_account_id": { "type": "string", "description": "Monthly only: a savings account of the same space whose incoming transfers are tagged to this goal by a new automation rule, including the ones since the start of this month. Call list_accounts for ids." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["name", "kind"],
    respond: |call| Box::pin(create_savings_goal(call)),
    ..WRITE
};

async fn create_savings_goal(mut call: ToolCall) -> laravel::Result<Value> {
    call.refuse_lists(&["kind"])?;
    let kind = sent_kind(&call.arguments);
    let name_taken = name_taken(&call.user, &call.arguments, None).await?;
    validate_new(&call, kind, name_taken)?;

    let space = call.space().await?;
    let account = if kind == Some(SavingsGoalKind::Monthly) && call.arguments.has(AUTO_TAG) {
        Some(savings_account(&call, &space).await?)
    } else {
        None
    };
    if kind == Some(SavingsGoalKind::OneOff) {
        refuse_blank(&call, "target_date")?;
    }
    call.user.load(User::setting).await?;
    let auto_tags = account.is_some();
    let created =
        savings_goals::create_from_input(&call.user, &space, new_goal(&call.arguments, kind, account)).await?;
    let auto_tag = if auto_tags {
        let goal = SavingsGoal::find_or_fail(created.id).await?;

        Some(json!({
            "rule_id": goal.auto_tag_rule_id,
            "account_id": call.arguments.get(AUTO_TAG),
            "tagged_transactions": tagged_transactions(&goal).await?,
        }))
    } else {
        None
    };

    Ok(json!({
        "currency": call.user.currency_code,
        "savings_goal": shown_savings_goal(created.id).await?,
        "auto_tag": auto_tag,
    }))
}

/// `SavingsGoalWriteRules::forCreate`, with the tool's own rule for the account.
fn validate_new(call: &ToolCall, kind: Option<SavingsGoalKind>, name_taken: bool) -> laravel::Result<()> {
    let unique = |value: &Value| name_taken.then(|| name_unique_message(kind.is_some(), value));
    let uuid = |value: &Value| {
        let valid = value.as_str().is_some_and(|id| laravel_uuid(id).is_some());
        (!valid).then(|| "The :attribute field must be a valid UUID.".to_owned())
    };

    let mut validator = Validator::new(&call.arguments);
    if let Some(kind) = kind {
        other_kind_messages(&mut validator, kind);
    }
    amount_limit_messages(&mut validator, &call.user);
    validator
        .field(
            "name",
            &[Rule::Required, Rule::String, Rule::Max(255), Rule::Exists(&unique)],
        )
        .field("kind", &[Rule::Required, Rule::OneOf(&KINDS)]);
    if kind == Some(SavingsGoalKind::Monthly) {
        prohibit(&mut validator, &ONE_OFF_FIELDS);
        monthly_target_rules(&mut validator, Rule::Required);
        // `filled`: leaving the account out makes no rule, but naming none is refused.
        if call.arguments.get(AUTO_TAG).is_some_and(is_empty) {
            validator.add(
                AUTO_TAG,
                "auto_tag_account_id is empty. Pass the id of a savings account in the goal's space (list_accounts), or leave it out to create the goal without an automation rule.",
            );
        } else {
            validator.field(AUTO_TAG, &[Rule::Check(&uuid)]);
        }
    } else {
        if kind.is_some() {
            prohibit(&mut validator, &MONTHLY_FIELDS);
            prohibit(&mut validator, &[AUTO_TAG]);
        }
        one_off_target_rules(&mut validator, true);
    }

    validator.finish()
}

/// `assertSavingsAccount`: one of the caller's own in the goal's space that can feed it.
async fn savings_account(call: &ToolCall, space: &Space) -> laravel::Result<Account> {
    let account = call.account(space, AUTO_TAG).await?;
    let refusal = feed_refusal(
        &account,
        "Call list_accounts and pick one of type savings.",
        "link contributions with label_transaction.",
    )
    .await?;

    match refusal {
        Some(message) => Err(refused(AUTO_TAG, message)),
        None => Ok(account),
    }
}

/// How many transactions the goal's label is on, once its new rule went over the month's.
async fn tagged_transactions(goal: &SavingsGoal) -> laravel::Result<u64> {
    db::table("label_transaction")
        .join(
            "transactions",
            db::col("transactions.id").eq(db::col("label_transaction.transaction_id")),
        )
        .filter(db::col("label_transaction.label_id").eq(goal.label_id) & db::col("transactions.deleted_at").is_null())
        .count()
        .await
}

/// Blank text passes the rules of a date, an enum and a boolean, but no column of theirs holds it.
fn refuse_blank(call: &ToolCall, field: &str) -> laravel::Result<()> {
    if call.arguments.text(field).is_some_and(|text| text.trim().is_empty()) {
        return Err(laravel::Error::msg(format!("The `{field}` argument is blank.")));
    }

    Ok(())
}

// @parity mcp:tool:update_savings_goal
pub static UPDATE_SAVINGS_GOAL: Tool = Tool {
    name: "update_savings_goal",
    description: "Edit a savings goal; only the fields you pass change. Its kind is fixed. A monthly target change applies to the month in progress and later ones, never to past months.",
    arguments: || {
        json!({
            "savings_goal_id": { "type": "string", "description": "Id of the goal to edit. Call list_savings_goals to see valid ids." },
            "name": { "type": "string", "description": "New name, which also renames its label." },
            "target_amount": { "type": "integer", "description": "One-off only: new total, in minor units." },
            "initial_amount": { "type": "integer", "description": "One-off only: new starting amount, in minor units." },
            "target_date": { "type": ["string", "null"], "description": "One-off only: new target date, YYYY-MM-DD, or null to clear it." },
            "monthly_target_type": { "type": "string", "enum": TARGET_TYPES, "description": "Monthly only. Send it with the matching value: \"amount\" with monthly_target_amount, \"income_rate\" with monthly_target_rate. Switching type clears the other value." },
            "monthly_target_amount": { "type": "integer", "description": "Monthly with \"amount\": new sum each month, in minor units." },
            "monthly_target_rate": { "type": "number", "description": "Monthly with \"income_rate\": new percentage of income, above 0 and up to 100." },
            "notify_on_month_end_reminder": { "type": "boolean", "description": "Monthly only: turn the month-end reminder email on or off." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["savings_goal_id"],
    respond: |call| Box::pin(update_savings_goal(call)),
    ..DESTRUCTIVE
};

async fn update_savings_goal(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let mut goal = call.savings_goal(&space).await?;
    if goal.is_archived() {
        let message = format!(
            "Savings goal {} is archived and can no longer be changed. Archiving and deleting goals happen in the Whisper Money app.",
            call.arguments
                .get("savings_goal_id")
                .map(php_string)
                .unwrap_or_default()
        );

        return Err(refused("savings_goal_id", message));
    }
    let name_taken = name_taken(&call.user, &call.arguments, goal.label_id).await?;
    validate_edit(&call, &goal, name_taken)?;
    if goal.is_monthly() {
        refuse_blank(&call, "monthly_target_type")?;
        // Blank reads as off, so it only changes a reminder that is on.
        if goal.notify_on_month_end_reminder {
            refuse_blank(&call, "notify_on_month_end_reminder")?;
        }
    } else {
        refuse_blank(&call, "target_date")?;
    }

    let changes = goal_changes(&call.arguments, &goal);
    std::slice::from_mut(&mut goal).load(SavingsGoal::user).await?;
    savings_goals::update(&mut goal, changes).await?;

    Ok(json!({
        "currency": call.user.currency_code,
        "savings_goal": shown_savings_goal(goal.id).await?,
    }))
}

/// `SavingsGoalWriteRules::forUpdate`, then the refusal of an edit that names no field.
fn validate_edit(call: &ToolCall, goal: &SavingsGoal, name_taken: bool) -> laravel::Result<()> {
    let unique = |value: &Value| name_taken.then(|| name_unique_message(true, value));

    let mut validator = Validator::new(&call.arguments);
    other_kind_messages(&mut validator, goal.kind);
    amount_limit_messages(&mut validator, &call.user);
    validator
        .message(
            "kind.prohibited",
            "A goal's kind is fixed once created. To switch, create a new goal of the other kind.",
        )
        .field(
            "name",
            &[
                Rule::Sometimes,
                Rule::Required,
                Rule::String,
                Rule::Max(255),
                Rule::Exists(&unique),
            ],
        )
        .field("kind", &[Rule::Prohibited]);
    if goal.is_monthly() {
        prohibit(&mut validator, &ONE_OFF_FIELDS);
        monthly_target_rules(
            &mut validator,
            Rule::RequiredWith(&["monthly_target_amount", "monthly_target_rate"]),
        );
    } else {
        prohibit(&mut validator, &MONTHLY_FIELDS);
        prohibit(&mut validator, &[AUTO_TAG]);
        one_off_target_rules(&mut validator, false);
    }
    validator.finish()?;

    let names_a_field = ["name", "kind"]
        .iter()
        .chain(&ONE_OFF_FIELDS)
        .chain(&MONTHLY_FIELDS)
        .chain((!goal.is_monthly()).then_some(&AUTO_TAG))
        .any(|field| call.arguments.has(field));
    if !names_a_field {
        return Err(refused(
            "savings_goal_id",
            "Nothing to change: pass at least one field to update.",
        ));
    }

    Ok(())
}
