//! `App\Services\TransactionSplitter`: splitting a transaction into parts, and putting it back
//! together. The original row never goes away: it is soft-deleted, which takes it out of every
//! list, total and budget while keeping the `dedup_fingerprint` the bank sync looks for (that
//! lookup reads trashed rows), so the next sync doesn't re-create what the user just split.

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::InvalidInput;

use crate::enums::CategorySource;
use crate::events::{TransactionCreated, TransactionDeleted, TransactionUpdated};
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Label, Transaction};

pub const MAX_PARTS: usize = 20;

/// `TransactionSplitter::splitPartError`.
pub const SPLIT_PART_UNSPLITTABLE: &str =
    "That transaction is already one part of a split. Merge the split back before splitting again.";

const NOT_A_SPLIT_PART: &str = "That transaction is not part of a split, so there is nothing to merge.";

/// One part as asked for: its amount in minor units, and its own category and labels.
#[derive(Clone, Debug)]
pub struct Part {
    pub amount: i64,
    pub category_id: Option<Uuid>,
    pub label_ids: Vec<Uuid>,
}

/// Replaces `transaction` with its parts, each with its labels loaded.
///
/// # Errors
///
/// Fails with a validation error when the transaction is itself a part, when the parts don't
/// divide it, when a part adds an archived label the original doesn't carry, or when someone split
/// it first; and when the rows can't be written.
pub async fn split(transaction: &Transaction, parts: &[Part]) -> laravel::Result<Vec<Transaction>> {
    if transaction.is_split_part() {
        return Err(invalid("transaction_id", SPLIT_PART_UNSPLITTABLE));
    }
    if let Some(error) = parts_error(transaction, parts) {
        return Err(invalid("splits", &error));
    }
    ensure_part_labels_assignable(transaction, parts).await?;

    let created = db::transaction(async |_| replace_with_parts(transaction.id, parts).await).await?;

    created.ok_or_else(|| {
        invalid(
            "splits",
            "This transaction has already been split. Merge it back before splitting again.",
        )
    })
}

/// Merges a split back, from any one of its parts: every part goes away and the original comes back
/// with the category it had before.
///
/// # Errors
///
/// Fails with a validation error when `part` isn't a part of a split, and when the rows can't be
/// written.
pub async fn merge(part: &Transaction) -> laravel::Result<Transaction> {
    let original = match part.split_parent_id {
        Some(parent_id) => {
            Transaction::query()
                .filter(Transaction::id.eq(parent_id))
                .first()
                .await?
        }
        None => None,
    };
    let Some(original) = original else {
        return Err(invalid("transaction_id", NOT_A_SPLIT_PART));
    };

    db::transaction(async |_| {
        let parts = original.splits().get().await?;
        for mut part in parts {
            soft_delete(&mut part).await?;
        }
        if original.deleted_at.is_some() {
            restore(original.clone()).await?;
        }
        Ok(())
    })
    .await?;

    Transaction::query()
        .filter(Transaction::id.eq(original.id))
        .first()
        .await?
        .or_abort(404)
}

/// Why `part` can't be merged back (`TransactionSplitter::mergeError`): it isn't one part of a
/// split, its original row gone or never there.
///
/// # Errors
///
/// Fails when the original can't be read.
pub async fn merge_error(part: &Transaction) -> laravel::Result<Option<&'static str>> {
    let Some(parent_id) = part.split_parent_id else {
        return Ok(Some(NOT_A_SPLIT_PART));
    };
    let exists = Transaction::query()
        .filter(Transaction::id.eq(parent_id))
        .exists()
        .await?;

    Ok((!exists).then_some(NOT_A_SPLIT_PART))
}

/// Why `parts` can't replace the transaction, or `None` when they can: they add up to the original,
/// and every one moves money the same way it did.
#[must_use]
pub fn parts_error(transaction: &Transaction, parts: &[Part]) -> Option<String> {
    if parts.len() < 2 || parts.len() > MAX_PARTS {
        return Some(format!("A split needs between 2 and {MAX_PARTS} parts."));
    }
    if parts.iter().any(|part| part.amount == 0) {
        return Some("Every part of a split needs an amount.".to_owned());
    }
    if parts.iter().map(|part| part.amount).sum::<i64>() != transaction.amount {
        return Some(format!(
            "The parts must add up to the original amount of {} (in minor units).",
            transaction.amount
        ));
    }
    let moves_the_same_way = |amount: i64| (amount > 0) == (transaction.amount > 0);

    (!parts.iter().all(|part| moves_the_same_way(part.amount)))
        .then(|| "Every part must move money the same way as the original.".to_owned())
}

/// A part may carry the labels of the transaction it splits, archived ones included, but no other
/// archived label (`ArchivedLabelGuard::ensureAssignable` per part).
async fn ensure_part_labels_assignable(transaction: &Transaction, parts: &[Part]) -> laravel::Result<()> {
    let carried = transaction.label_ids().await?;
    for (index, part) in parts.iter().enumerate() {
        let added: Vec<Uuid> = part
            .label_ids
            .iter()
            .copied()
            .filter(|id| !carried.contains(id))
            .collect();
        if added.is_empty() {
            continue;
        }
        let archived = Label::query()
            .filter(Label::id.is_in(added) & Label::not_deleted())
            .get()
            .await?
            .into_iter()
            .find(Archivable::is_archived);
        if let Some(label) = archived {
            return Err(invalid(&format!("splits.{index}.label_ids"), &label.archived_message()));
        }
    }

    Ok(())
}

/// Replaces the original with its parts, or `None` when someone got there first. The row is locked
/// for the length of the split, so two splits can't each make a full set of parts off one amount.
async fn replace_with_parts(id: Uuid, parts: &[Part]) -> laravel::Result<Option<Vec<Transaction>>> {
    let original = Transaction::query()
        .filter(Transaction::id.eq(id) & Transaction::not_deleted())
        .lock_for_update()
        .first()
        .await?;
    let Some(mut original) = original else {
        return Ok(None);
    };
    if original.splits().exists().await? {
        return Ok(None);
    }

    let mut created = Vec::with_capacity(parts.len());
    for part in parts {
        created.push(create_part(&original, part).await?);
    }
    soft_delete(&mut original).await?;

    Ok(Some(created))
}

/// One part: the original in every respect except the amount, the category and the labels. The
/// bank's own identifiers and the AI and rule provenance stay behind on the original (PHP's
/// `replicate([...])`).
async fn create_part(original: &Transaction, part: &Part) -> laravel::Result<Transaction> {
    let created = Transaction::create()
        .user_id(original.user_id)
        .account_id(original.account_id)
        .space_id(original.space_id)
        .import_id(original.import_id)
        .split_parent_id(Some(original.id))
        .description(original.description.clone())
        .source_description(original.source_description.clone())
        .original_description(original.original_description.clone())
        .transaction_date(original.transaction_date)
        .source_date(original.source_date)
        .amount(part.amount)
        .ownership_percentage(original.ownership_percentage.clone())
        .currency_code(original.currency_code.clone())
        .notes(original.notes.clone())
        .source(original.source)
        .creditor_name(original.creditor_name.clone())
        .debtor_name(original.debtor_name.clone())
        .category_id(part.category_id)
        .category_source(part.category_id.map(|_| CategorySource::Manual))
        .await?;

    TransactionCreated {
        transaction: created.clone(),
    }
    .dispatch()
    .await?;
    created.sync_labels(part.label_ids.clone()).await?;

    Transaction::query()
        .filter(Transaction::id.eq(created.id))
        .with(Transaction::labels)
        .first()
        .await?
        .or_abort(500)
}

/// `$transaction->delete()` on the soft-deleting model: `deleted_at` and `updated_at`, then the
/// `deleted` event.
async fn soft_delete(transaction: &mut Transaction) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .update()
        .deleted_at(now)
        .await?;
    transaction.deleted_at = Some(now);
    transaction.updated_at = Some(now);
    TransactionDeleted {
        transaction: transaction.clone(),
    }
    .dispatch()
    .await
}

/// `$transaction->restore()`: a save of `deleted_at`, which fires the `updated` event.
async fn restore(mut transaction: Transaction) -> laravel::Result<()> {
    let now = laravel::now().timestamp();
    Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .update()
        .deleted_at(None::<laravel::time::Timestamp>)
        .await?;
    transaction.deleted_at = None;
    transaction.updated_at = Some(now);
    TransactionUpdated {
        transaction,
        changed: vec!["deleted_at".to_owned(), "updated_at".to_owned()],
    }
    .dispatch()
    .await
}

fn invalid(field: &str, message: &str) -> laravel::Error {
    let mut errors = InvalidInput::new();
    errors.add(field.to_owned(), message.to_owned());
    errors.into()
}
