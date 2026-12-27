//! The staged rows of a full import: `ImportTransactionWriter` and `ImportBalanceWriter`.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;
use laravel::db::values;
use laravel::model::row;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::categories::CategoryIds;
use crate::enums::{CategorySource, ImportChunkKind, TransactionSource};
use crate::events::TransactionCreated;
use crate::jobs::{MatchTransactionsToForecast, ReassignTransactionsToBudgets};
use crate::models::{Account, AccountBalance, Import, ImportChunk, Transaction};
use crate::services::forecast::audience;
use crate::services::imports::accounts::AccountMap;
use crate::services::transaction_duplicates;

/// Writes the staged movements chunk by chunk, leaving out what a preexisting target account
/// already held, until none is left (`true`) or the deadline passes (`false`).
///
/// Each row is created on its own and dispatches `TransactionCreated`, so the automation rules
/// meet it as they meet a hand-made one; a row categorized by the file is marked as categorized
/// by hand. Budgets are reassigned once per chunk, without notifications, and the chunk's rows are
/// matched to the forecast in one job for an owner the forecast is for.
pub async fn write_transactions(
    import: &mut Import,
    accounts: &AccountMap,
    category_ids: &CategoryIds,
    deadline: Timestamp,
) -> laravel::Result<bool> {
    let mut writer = TransactionWriter::resume(import).await?;

    while let Some(chunk) = import.next_chunk(ImportChunkKind::Transactions).await? {
        if laravel::now().timestamp() >= deadline {
            return Ok(false);
        }

        db::transaction(async |_| writer.write_chunk(import, accounts, category_ids, chunk).await).await?;
    }

    Ok(true)
}

#[derive(Default)]
struct TransactionWriter {
    totals: BTreeMap<&'static str, i64>,
    /// Account id => what it held before the import, as `[processed order]` per-account tallies.
    per_account: Vec<Value>,
    external_ids: HashMap<Uuid, HashSet<String>>,
    duplicate_keys: HashMap<Uuid, HashSet<String>>,
    /// Whether the owner's rows are matched to the forecast, asked once per run.
    matches_forecast: Option<bool>,
}

impl TransactionWriter {
    /// Picks the counts up from the import row: a resumed run keeps adding to them.
    async fn resume(import: &mut Import) -> laravel::Result<Self> {
        let stats = import.stats.clone().unwrap_or(Value::Null);
        let count = |name: &str| stats["transactions"][name].as_i64();
        let total = match count("total") {
            Some(total) => total,
            None => import.staged_row_count(ImportChunkKind::Transactions).await?,
        };
        let totals = BTreeMap::from([
            ("total", total),
            ("processed", count("processed").unwrap_or(0)),
            ("imported", count("imported").unwrap_or(0)),
            ("duplicates", count("duplicates").unwrap_or(0)),
            ("skipped", count("skipped").unwrap_or(0)),
        ]);
        let per_account = stats["per_account"].as_array().cloned().unwrap_or_default();

        import.record_stats(json!({ "transactions": totals })).await?;

        Ok(Self {
            totals,
            per_account,
            ..Self::default()
        })
    }

    async fn write_chunk(
        &mut self,
        import: &mut Import,
        accounts: &AccountMap,
        category_ids: &CategoryIds,
        chunk: ImportChunk,
    ) -> laravel::Result<()> {
        let mut created_ids = Vec::new();
        for row in chunk.rows.as_array().into_iter().flatten() {
            if let Some(id) = self.write_row(import, accounts, category_ids, row).await? {
                created_ids.push(id);
            }
            *self.totals.entry("processed").or_default() += 1;
        }

        if !created_ids.is_empty() {
            ReassignTransactionsToBudgets {
                transaction_ids: created_ids.clone(),
                notify: false,
            }
            .dispatch()
            .await?;

            // Both wait for the chunk's commit (PHP's `afterCommit()`): the rows only exist then.
            // Boxed: asking the flag store would otherwise grow every import future on the stack.
            if Box::pin(self.matches_forecast(import)).await? {
                MatchTransactionsToForecast {
                    transaction_ids: created_ids,
                }
                .dispatch()
                .await?;
            }
        }

        chunk.delete().await?;

        import
            .record_stats(json!({ "transactions": self.totals, "per_account": self.per_account }))
            .await
    }

    async fn matches_forecast(&mut self, import: &Import) -> laravel::Result<bool> {
        if let Some(matches) = self.matches_forecast {
            return Ok(matches);
        }
        let matches = audience::matches_transactions_of_owner(import.user_id).await?;
        self.matches_forecast = Some(matches);

        Ok(matches)
    }

    async fn write_row(
        &mut self,
        import: &Import,
        accounts: &AccountMap,
        category_ids: &CategoryIds,
        row: &Value,
    ) -> laravel::Result<Option<Uuid>> {
        let Some(account) = row["account_key"].as_str().and_then(|key| accounts.target_for(key)) else {
            *self.totals.entry("skipped").or_default() += 1;
            return Ok(None);
        };
        let date: Date = row["date"].as_str().unwrap_or_default().parse()?;
        let amount = integer(&row["amount"])?;
        let description = row["description"].as_str().unwrap_or_default();

        if self
            .is_duplicate(import, accounts, account, row, date, amount, description)
            .await?
        {
            self.tally(accounts, account, "duplicates");
            return Ok(None);
        }

        let category_id = row["category_key"]
            .as_str()
            .and_then(|key| category_ids.get(key))
            .copied();
        let transaction = Transaction::create()
            .user_id(import.user_id)
            .space_id(account.space_id)
            .account_id(account.id)
            .import_id(Some(import.id))
            .transaction_date(date)
            .amount(amount)
            .currency_code(row["currency_code"].as_str().unwrap_or(&account.currency_code))
            .description(description)
            .notes(row["notes"].as_str().map(str::to_owned))
            .category_id(category_id)
            .category_source(category_id.map(|_| CategorySource::Manual))
            .source(TransactionSource::Imported)
            .external_transaction_id(row["external_id"].as_str().map(str::to_owned))
            .await?;
        let id = transaction.id;

        TransactionCreated { transaction }.dispatch().await?;
        self.tally(accounts, account, "imported");

        Ok(Some(id))
    }

    /// Only an account that held data before the import can already have a row, and only what it
    /// held then counts: the other app's id, or the same day, amount and description.
    #[allow(clippy::too_many_arguments, reason = "the row's parsed fields travel with it")]
    async fn is_duplicate(
        &mut self,
        import: &Import,
        accounts: &AccountMap,
        account: &Account,
        row: &Value,
        date: Date,
        amount: i64,
        description: &str,
    ) -> laravel::Result<bool> {
        if !accounts.is_preexisting(account) {
            return Ok(false);
        }

        let external_ids = match self.external_ids.entry(account.id) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => {
                let held = transaction_duplicates::held_rows(account.id, Some(import.id))
                    .filter(Transaction::external_transaction_id.is_not_null())
                    .pluck(Transaction::external_transaction_id)
                    .await?;
                slot.insert(held.into_iter().flatten().collect())
            }
        };
        if let Some(external_id) = row["external_id"].as_str()
            && external_ids.contains(external_id)
        {
            return Ok(true);
        }

        let keys = match self.duplicate_keys.entry(account.id) {
            Entry::Occupied(held) => held.into_mut(),
            Entry::Vacant(slot) => {
                let held = transaction_duplicates::held_rows(account.id, Some(import.id))
                    .get()
                    .await?;
                slot.insert(
                    held.iter()
                        .map(|row| transaction_duplicates::key(row.transaction_date, row.amount, row.source_text()))
                        .collect(),
                )
            }
        };

        Ok(keys.contains(&transaction_duplicates::key(date, amount, description)))
    }

    fn tally(&mut self, accounts: &AccountMap, account: &Account, outcome: &'static str) {
        let id = json!(account.id);
        let index = match self.per_account.iter().position(|entry| entry["account_id"] == id) {
            Some(index) => index,
            None => {
                self.per_account.push(json!({
                    "account_id": account.id,
                    "name": account.name,
                    "created": !accounts.is_preexisting(account),
                    "imported": 0,
                    "duplicates": 0,
                }));
                self.per_account.len() - 1
            }
        };
        let entry = &mut self.per_account[index][outcome];
        *entry = json!(entry.as_i64().unwrap_or(0) + 1);
        *self.totals.entry(outcome).or_default() += 1;
    }
}

/// Writes the daily balances, one row per account and day, as balances the file gave. An account
/// the import created takes every one; one of the user's own only the days it had none for.
pub async fn write_balances(import: &mut Import, accounts: &AccountMap) -> laravel::Result<()> {
    let mut imported: u64 = 0;
    let total = import.staged_row_count(ImportChunkKind::Balances).await?;
    import
        .record_stats(json!({ "balances": { "total": total, "imported": imported } }))
        .await?;

    while let Some(chunk) = import.next_chunk(ImportChunkKind::Balances).await? {
        let (created, preexisting) = balance_rows(accounts, &chunk.rows)?;

        db::transaction(async |_| {
            let import_id = import.id;
            let to_row = |(account_id, date, balance): &(Uuid, Date, i64)| {
                row!(AccountBalance {
                    account_id: *account_id,
                    balance_date: *date,
                    balance: *balance,
                    derived: false,
                    import_id: Some(import_id),
                })
            };
            if !created.is_empty() {
                AccountBalance::upsert(
                    created.iter().map(to_row),
                    (AccountBalance::account_id, AccountBalance::balance_date),
                    (
                        AccountBalance::balance,
                        AccountBalance::derived,
                        AccountBalance::import_id,
                    ),
                )
                .await?;
            }
            imported += created.len() as u64;
            if !preexisting.is_empty() {
                let now = laravel::now().timestamp();
                let rows: Vec<_> = preexisting
                    .iter()
                    .map(|(account_id, date, balance)| {
                        values! {
                            id: laravel::str::uuid(),
                            account_id: *account_id,
                            balance_date: *date,
                            balance: *balance,
                            derived: false,
                            import_id: import_id,
                            created_at: now,
                            updated_at: now,
                        }
                    })
                    .collect();
                imported += db::table("account_balances").insert_or_ignore(rows).await?;
            }

            chunk.delete().await?;
            import
                .record_stats(json!({ "balances": { "total": total, "imported": imported } }))
                .await
        })
        .await?;
    }

    Ok(())
}

type BalanceRow = (Uuid, Date, i64);

/// A chunk split into the rows for accounts the import created and for the user's own, keeping
/// the last balance of each account and day, in the order each pair first came.
fn balance_rows(accounts: &AccountMap, rows: &Value) -> laravel::Result<(Vec<BalanceRow>, Vec<BalanceRow>)> {
    let mut split: [Vec<BalanceRow>; 2] = [Vec::new(), Vec::new()];
    let mut positions: HashMap<(Uuid, Date), usize> = HashMap::new();
    for row in rows.as_array().into_iter().flatten() {
        let Some(account) = row["account_key"]
            .as_str()
            .and_then(|key| accounts.balance_target_for(key))
        else {
            continue;
        };
        let date: Date = row["date"].as_str().unwrap_or_default().parse()?;
        let balance = integer(&row["balance"])?;
        let side = &mut split[usize::from(accounts.is_preexisting(account))];
        match positions.entry((account.id, date)) {
            Entry::Occupied(position) => side[*position.get()].2 = balance,
            Entry::Vacant(slot) => {
                slot.insert(side.len());
                side.push((account.id, date, balance));
            }
        }
    }
    let [created, preexisting] = split;

    Ok((created, preexisting))
}

/// A staged amount: the chunk keeps what the browser sent, an integer or its digits as text.
fn integer(value: &Value) -> laravel::Result<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
        .ok_or_else(|| laravel::Error::msg("A staged row holds an amount that is not a whole number."))
}
