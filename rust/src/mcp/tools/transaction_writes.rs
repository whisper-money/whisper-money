//! The tools that write transactions.

use indexmap::IndexSet;
use laravel::str::Uuid;
use serde_json::{Value, json};

use super::transactions::{shown_transaction, shown_transactions};
use crate::actions::transactions;
use crate::currencies;
use crate::http::handlers::api_v1::Owned;
use crate::http::handlers::api_v1::input::{Rule, Validator};
use crate::http::handlers::api_v1::transaction_splits::{part_rules, sent_parts};
use crate::http::handlers::api_v1::transactions::{
    self as api, Recorded, SPLIT_PART_UNDELETABLE, balance_asked, locked_core_field_error, locked_core_fields,
};
use crate::mcp::tool::{DESTRUCTIVE, Tool, ToolCall, WRITE, refused};
use crate::models::{Label, Space};
use crate::services::transaction_splitter;

// @parity mcp:tool:create_transaction
pub static CREATE_TRANSACTION: Tool = Tool {
    name: "create_transaction",
    description: "Create a manual transaction on any account, bank-connected ones included. Amount is signed: negative for an expense, positive for income. Nothing dedups it, so add only what the bank will not sync.",
    arguments: || {
        json!({
            "account_id": { "type": "string", "description": "Id of the account to add the transaction to." },
            "description": { "type": "string", "description": "Human-readable description." },
            "amount": { "type": "integer", "description": "Signed amount in the minor units of currency_code, which defaults to the account currency. Negative = expense, positive = income." },
            "transaction_date": { "type": "string", "description": "Transaction date, YYYY-MM-DD." },
            "currency_code": { "type": "string", "description": "ISO 4217 currency code (3 letters). Defaults to the account currency." },
            "category_id": { "type": "string", "description": "Optional category id to assign." },
            "creditor_name": { "type": "string", "description": "Optional creditor (payee) name." },
            "debtor_name": { "type": "string", "description": "Optional debtor (payer) name." },
            "notes": { "type": "string", "description": "Optional free-text notes." },
            "label_ids": { "type": "array", "items": { "type": "string" }, "description": "Optional label ids to attach. Archived labels (see list_labels) are refused." },
            "update_balance": { "type": "boolean", "description": "When true, shift the account balance snapshots by this amount. Ignored on connected accounts, whose balances come from the bank, and on credit cards that track a limit instead of a balance. Default false." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["account_id", "description", "amount", "transaction_date"],
    respond: |call| Box::pin(create_transaction(call)),
    ..WRITE
};

async fn create_transaction(mut call: ToolCall) -> laravel::Result<Value> {
    validate(&call, true)?;
    let space = call.space().await?;
    let account = call.account(&space, "account_id").await?;
    call.own_ids(&space, "label_ids", Owned::Labels).await?;
    if call.filled("category_id") {
        call.category(&space, "category_id").await?;
    }

    let Recorded {
        id,
        day,
        balance_updated,
    } = api::record(&call.user, &space, &account, &call.arguments).await?;
    let mut transaction = shown_transaction(id).await?;
    transaction["date"] = json!(day);

    Ok(json!({ "transaction": transaction, "balance_updated": balance_updated }))
}

/// `TransactionWriteRules::createRules` and `updateRules`.
fn validate(call: &ToolCall, creating: bool) -> laravel::Result<()> {
    let codes: Vec<&str> = currencies::account_codes().collect();
    let name = [Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(255)];
    let mut validator = Validator::new(&call.arguments);
    if creating {
        validator.field("account_id", &[Rule::Required, Rule::String]);
    }

    api::core_field_rules(&mut validator, &codes, creating);

    validator
        .field(
            "notes",
            &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(10_000)],
        )
        .field("creditor_name", &name)
        .field("debtor_name", &name)
        .finish()
}

// @parity mcp:tool:update_transaction
pub static UPDATE_TRANSACTION: Tool = Tool {
    name: "update_transaction",
    description: "Edit a transaction; only the fields you pass change. Notes and category work on any transaction; date and description on any but a split part; the other fields only on manual ones.",
    arguments: || {
        json!({
            "transaction_id": { "type": "string", "description": "Id of the transaction to edit." },
            "description": { "type": "string", "description": "New description. Renaming a bank/imported transaction keeps the text it arrived with in source_description, which import dedup and automation rules keep matching on." },
            "amount": { "type": "integer", "description": "New signed amount, in the minor units of the transaction's own currency." },
            "transaction_date": { "type": "string", "description": "New transaction date, YYYY-MM-DD." },
            "currency_code": { "type": "string", "description": "New ISO 4217 currency code (3 letters)." },
            "account_id": { "type": "string", "description": "Move the transaction to another account." },
            "category_id": { "type": "string", "description": "New category id, or null to clear the category." },
            "creditor_name": { "type": "string", "description": "New creditor (payee) name." },
            "debtor_name": { "type": "string", "description": "New debtor (payer) name." },
            "notes": { "type": "string", "description": "New free-text notes, or null to clear them. Editable on any transaction, bank/imported ones and split parts included." },
            "update_balance": { "type": "boolean", "description": "When true and the amount/date/account changed, move the account balance snapshots accordingly. Ignored on connected accounts, whose balances come from the bank, and on credit cards that track a limit instead of a balance. Default false." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["transaction_id"],
    respond: |call| Box::pin(update_transaction(call)),
    ..DESTRUCTIVE
};

async fn update_transaction(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let transaction = call.transaction(&space).await?;
    let locked = locked_core_fields(&transaction, &call.arguments);
    let labels_hint = ", and label_transaction handles its labels";
    if let Some(error) = locked_core_field_error(&transaction, &locked, labels_hint) {
        return Err(refused("transaction_id", error));
    }
    validate(&call, false)?;
    if call.arguments.has("account_id") {
        call.account(&space, "account_id").await?;
    }
    if call.filled("category_id") {
        call.category(&space, "category_id").await?;
    }

    let changes = api::changes(&call.arguments)?;
    let (transaction, balance_updated) =
        transactions::update(transaction, changes, balance_asked(&call.arguments)).await?;

    Ok(json!({
        "transaction": shown_transaction(transaction.id).await?,
        "balance_updated": balance_updated,
    }))
}

// @parity mcp:tool:delete_transaction
pub static DELETE_TRANSACTION: Tool = Tool {
    name: "delete_transaction",
    description: "Delete a transaction, bank/imported ones included: the next bank sync does not bring it back. One part of a split cannot be deleted; merge the split first.",
    arguments: || {
        json!({
            "transaction_id": { "type": "string", "description": "Id of the transaction to delete." },
            "update_balance": { "type": "boolean", "description": "When true, reverse this transaction from the account balance snapshots. Ignored on connected accounts, whose balances come from the bank, and on credit cards that track a limit instead of a balance. Default false." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["transaction_id"],
    respond: |call| Box::pin(delete_transaction(call)),
    ..DESTRUCTIVE
};

async fn delete_transaction(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let transaction = call.transaction(&space).await?;
    if transaction.is_split_part() {
        return Err(refused("transaction_id", SPLIT_PART_UNDELETABLE));
    }

    let id = transaction.id;
    let balance_updated = transactions::delete(transaction, balance_asked(&call.arguments)).await?;

    Ok(json!({ "deleted": true, "id": id, "balance_updated": balance_updated }))
}

// @parity mcp:tool:split_transaction
pub static SPLIT_TRANSACTION: Tool = Tool {
    name: "split_transaction",
    description: "Split one transaction into 2-20 parts, each with its own category and labels. Works on bank transactions too. The parts must add up to the original and all move money the same way.",
    arguments: || {
        json!({
            "transaction_id": { "type": "string", "description": "Id of the transaction to split. A part of an existing split cannot be split again — merge it back first." },
            "splits": { "type": "array", "items": { "type": "object", "properties": { "amount": { "type": "integer", "description": "Signed amount in the transaction currency's minor units. Must have the same sign as the original: parts of an expense are all negative." }, "category_id": { "type": "string", "description": "Category for this part. Omit to leave it uncategorized." }, "label_ids": { "type": "array", "items": { "type": "string" }, "description": "Label ids for this part. Defaults to none; the original's labels are not copied. An archived label is refused unless the original carries it." } }, "required": ["amount"] }, "description": "The parts to create, 2 to 20 of them. Their amounts must add up to the original amount exactly." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["transaction_id", "splits"],
    respond: |call| Box::pin(split_transaction(call)),
    ..DESTRUCTIVE
};

async fn split_transaction(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let transaction = call.transaction(&space).await?;
    let mut validator = Validator::new(&call.arguments);
    part_rules(&mut validator, &|_| None, &|_| None);
    validator.finish()?;
    refuse_foreign_parts(&call, &space, "splits.*.category_id", Owned::Categories).await?;
    refuse_foreign_parts(&call, &space, "splits.*.label_ids", Owned::Labels).await?;

    let parts = transaction_splitter::split(&transaction, &sent_parts(&call.arguments)).await?;
    let ids: Vec<Uuid> = parts.iter().map(|part| part.id).collect();

    Ok(json!({
        "space_id": space.id,
        "split_into": ids.len(),
        "parts": shown_transactions(&ids).await?,
    }))
}

/// `assertIdsExistInSpace`: every id the parts carry at `path` must be the caller's in the space.
async fn refuse_foreign_parts(call: &ToolCall, space: &Space, path: &str, kind: Owned) -> laravel::Result<()> {
    let reached = call.arguments.reached(path);
    let ids: IndexSet<&str> = reached
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| !matches!(*id, "" | "0"))
        .collect();
    if kind.found(&call.user, space, Some(&json!(ids))).await?.len() == ids.len() {
        return Ok(());
    }

    let (noun, plural) = kind.names();
    Err(refused(
        "splits",
        format!(
            "One or more {noun} ids are not yours in space {}. Call list_{plural} to see valid ids.",
            space.id
        ),
    ))
}

// @parity mcp:tool:merge_transaction_splits
pub static MERGE_TRANSACTION_SPLITS: Tool = Tool {
    name: "merge_transaction_splits",
    description: "Merge a split back into the single transaction it came from. Pass any one of its parts. The category, labels and notes on every part are lost.",
    arguments: || {
        json!({
            "transaction_id": { "type": "string", "description": "Id of any part of the split. Parts carry a split_parent_id; transactions without one are not part of a split." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["transaction_id"],
    respond: |call| Box::pin(merge_transaction_splits(call)),
    ..DESTRUCTIVE
};

async fn merge_transaction_splits(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let part = call.transaction(&space).await?;
    let original = transaction_splitter::merge(&part).await?;

    Ok(json!({
        "space_id": space.id,
        "merged": true,
        "transaction": shown_transaction(original.id).await?,
    }))
}

// @parity mcp:tool:categorize_transaction
pub static CATEGORIZE_TRANSACTION: Tool = Tool {
    name: "categorize_transaction",
    description: "Set (or clear) the category of any transaction, including bank/imported ones. Marks the category as manually assigned. Pass category_id: null to remove the category.",
    arguments: || {
        json!({
            "transaction_id": { "type": "string", "description": "Id of the transaction to categorize." },
            "category_id": { "type": "string", "description": "Category id to assign, or null to remove the category." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["transaction_id", "category_id"],
    respond: |call| Box::pin(categorize_transaction(call)),
    ..WRITE
};

async fn categorize_transaction(mut call: ToolCall) -> laravel::Result<Value> {
    if !call.arguments.has("category_id") {
        return Err(refused(
            "category_id",
            "Provide category_id to set the category (or null to remove it).",
        ));
    }

    let space = call.space().await?;
    let transaction = call.transaction(&space).await?;
    let category_id = if call.filled("category_id") {
        Some(call.category(&space, "category_id").await?.id)
    } else {
        None
    };
    let transaction = transactions::categorize(transaction, category_id).await?;

    Ok(json!({ "transaction": shown_transaction(transaction.id).await? }))
}

// @parity mcp:tool:label_transaction
pub static LABEL_TRANSACTION: Tool = Tool {
    name: "label_transaction",
    description: "Add and/or remove labels on any transaction, including bank/imported ones. Pass add_label_ids and/or remove_label_ids.",
    arguments: || {
        json!({
            "transaction_id": { "type": "string", "description": "Id of the transaction to label." },
            "add_label_ids": { "type": "array", "items": { "type": "string" }, "description": "Label ids to attach. An archived label (see list_labels) is refused unless the transaction already has it." },
            "remove_label_ids": { "type": "array", "items": { "type": "string" }, "description": "Label ids to detach. Archived labels can be removed." },
            "space": { "type": "string", "description": "Space id. Defaults to the personal space." },
        })
    },
    required: &["transaction_id"],
    respond: |call| Box::pin(label_transaction(call)),
    ..WRITE
};

async fn label_transaction(mut call: ToolCall) -> laravel::Result<Value> {
    let space = call.space().await?;
    let transaction = call.transaction(&space).await?;
    let add = call.own_ids(&space, "add_label_ids", Owned::Labels).await?;
    let remove = call.own_ids(&space, "remove_label_ids", Owned::Labels).await?;
    if add.is_empty() && remove.is_empty() {
        return Err(refused(
            "add_label_ids",
            "Provide add_label_ids and/or remove_label_ids (arrays of label ids).",
        ));
    }

    let carried = transaction.label_ids().await?;
    if let Some(label) = Label::first_newly_archived(&add, &carried).await? {
        return Err(refused("add_label_ids", label.archived_message()));
    }
    transactions::change_labels(&transaction, &carried, add, remove).await?;

    Ok(json!({ "transaction": shown_transaction(transaction.id).await? }))
}
