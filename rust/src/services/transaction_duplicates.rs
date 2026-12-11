//! `App\Services\TransactionDuplicateMatcher`: which incoming rows an account already holds, for
//! the imports that bring a file in on top of existing data.

use laravel::db;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;

use crate::models::Transaction;

/// The rows that count as already on the account: live ones, and a split original, deleted but its
/// money still there, spread over live parts. An import in progress passes its own id, so what it
/// wrote itself is never taken for something the account held.
pub fn held_rows(account_id: Uuid, except_import_id: Option<Uuid>) -> db::Builder<Transaction> {
    let query = Transaction::query().filter(
        Transaction::account_id.eq(account_id) & (Transaction::deleted_at.is_null() | Transaction::splits.exists()),
    );

    match except_import_id {
        Some(import_id) => query.filter(Transaction::import_id.is_null() | Transaction::import_id.ne(import_id)),
        None => query,
    }
}

/// A row's day, amount and description, lower-cased with every whitespace run (non-breaking
/// spaces included, as JavaScript's `\s` reads them) collapsed to one space.
#[must_use]
pub fn key(day: Date, amount: i64, description: &str) -> String {
    let lowered = description.to_lowercase();
    let words: Vec<&str> = lowered
        .split(|char: char| (char.is_whitespace() && char != '\u{85}') || char == '\u{feff}')
        .filter(|word| !word.is_empty())
        .collect();

    format!("{day}|{amount}|{}", words.join(" "))
}
