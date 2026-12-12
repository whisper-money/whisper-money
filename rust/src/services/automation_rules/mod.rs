//! `App\Services\AutomationRuleService`: which of a user's rules matches a transaction, and what
//! applying a rule writes on it (the category, the note, the labels).

pub mod applier;
pub mod json_logic;

use std::collections::HashMap;

use laravel::db;
use laravel::model::ModelList;
use laravel::prelude::*;
use laravel::str::Uuid;

use self::json_logic::Php;
use crate::enums::CategorySource;
use crate::jobs::ReassignTransactionsToBudgets;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, AutomationRule, Transaction};
use crate::support::money;

/// The relations a rule's variables read: `eagerLoadsForRuleEvaluation`.
#[derive(Clone, Copy, Default)]
pub struct EagerLoads {
    pub account: bool,
    pub bank: bool,
    pub category: bool,
}

impl EagerLoads {
    pub const ALL: Self = Self {
        account: true,
        bank: true,
        category: true,
    };

    /// Adds these relations to a query of transactions.
    pub fn on(self, query: db::Builder<Transaction>) -> db::Builder<Transaction> {
        let query = match (self.bank, self.account) {
            (true, _) => query.with(Transaction::account.with(Account::bank)),
            (false, true) => query.with(Transaction::account),
            (false, false) => query,
        };

        if self.category {
            query.with(Transaction::category)
        } else {
            query
        }
    }
}

/// A rule with its conditions decoded and normalized once.
pub struct Rule {
    pub rule: AutomationRule,
    pub conditions: Php,
}

impl Rule {
    #[must_use]
    pub fn new(rule: AutomationRule) -> Self {
        let conditions = json_logic::normalize((&rule.rules_json).into());
        Self { rule, conditions }
    }

    /// The relations its variables read. A variable written as a `[name, default]` pair isn't one
    /// of them, as in PHP, so it reads an empty bank, account or category.
    #[must_use]
    pub fn eager_loads(&self) -> EagerLoads {
        let mut variables = Vec::new();
        collect_variables(&self.conditions, &mut variables);
        let has = |name: &str| variables.iter().any(|variable| variable == name);

        EagerLoads {
            bank: has("bank_name"),
            account: has("bank_name") || has("account_name"),
            category: has("category"),
        }
    }

    /// Whether the rule matches the transaction, reading only the relations it has loaded:
    /// `ruleMatches`.
    #[must_use]
    pub fn matches(&self, transaction: &Transaction) -> bool {
        json_logic::holds(&self.conditions, &transaction_data(transaction))
    }

    /// The labels applying the rule adds, from its loaded labels: archived ones are skipped.
    fn assignable_label_ids(&self) -> Vec<Uuid> {
        self.rule
            .labels
            .try_loaded()
            .unwrap_or_default()
            .iter()
            .filter(|label| !label.is_archived())
            .map(|label| label.id)
            .collect()
    }

    fn has_labels(&self) -> bool {
        !self.rule.labels.try_loaded().unwrap_or_default().is_empty()
    }

    /// `shouldSkipForOnlyUncategorized`: a category rule skips a categorized transaction, a
    /// labels-only rule one that already carries every label it would add.
    #[must_use]
    pub fn skips_for_only_uncategorized(&self, transaction: &Transaction) -> bool {
        if self.rule.action_category_id.is_some() {
            return transaction.category_id.is_some();
        }
        if !self.has_labels() {
            return false;
        }

        let carried = loaded_label_ids(transaction);
        self.assignable_label_ids().iter().all(|id| carried.contains(id))
    }
}

fn collect_variables(conditions: &Php, variables: &mut Vec<String>) {
    let Php::Array(entries) = conditions else {
        return;
    };

    for (key, value) in entries {
        if *key == json_logic::Key::Str("var".to_owned())
            && let Php::Str(name) = value
        {
            variables.push(name.clone());
        }
        collect_variables(value, variables);
    }
}

fn loaded_label_ids(transaction: &Transaction) -> Vec<Uuid> {
    transaction
        .labels
        .try_loaded()
        .unwrap_or_default()
        .iter()
        .map(|label| label.id)
        .collect()
}

/// What a rule reads of a transaction, before `prepareTransactionData` shapes it.
pub struct RuleInput<'a> {
    pub description: &'a str,
    pub amount: i64,
    pub currency_code: &'a str,
    pub transaction_date: String,
    pub notes: Option<&'a str>,
    pub creditor_name: Option<&'a str>,
    pub debtor_name: Option<&'a str>,
    pub bank_name: Option<&'a str>,
    pub account_name: Option<&'a str>,
    pub category: Option<&'a str>,
}

impl<'a> RuleInput<'a> {
    /// A transaction's fields and the relations it has loaded (a deleted account reads as none).
    #[must_use]
    pub fn of(transaction: &'a Transaction) -> Self {
        let account = transaction.account.try_loaded().filter(|account| !account.is_deleted());

        Self {
            description: &transaction.description,
            amount: transaction.amount,
            currency_code: &transaction.currency_code,
            transaction_date: transaction.transaction_date.to_string(),
            notes: transaction.notes.as_deref(),
            creditor_name: transaction.creditor_name.as_deref(),
            debtor_name: transaction.debtor_name.as_deref(),
            bank_name: account
                .and_then(|account| account.bank.try_loaded())
                .and_then(Option::as_ref)
                .map(|bank| bank.name.as_str()),
            account_name: account.map(|account| account.name.as_str()),
            category: transaction
                .category
                .try_loaded()
                .and_then(Option::as_ref)
                .map(|category| category.name.as_str()),
        }
    }

    /// `prepareTransactionData`: text lowercased with its runs of whitespace collapsed, the amount
    /// in major units, an empty bank or account name when there is none.
    #[must_use]
    pub fn data(&self) -> Php {
        let text = |value: Option<&str>| match value {
            Some(text) if !text.is_empty() && text != "0" => {
                Php::Str(collapse_whitespace(&json_logic::lowercase(text)))
            }
            _ => Php::Null,
        };

        Php::record([
            (
                "description",
                Php::Str(collapse_whitespace(&json_logic::lowercase(self.description))),
            ),
            ("amount", Php::Float(money::to_major(self.amount, self.currency_code))),
            ("transaction_date", Php::Str(self.transaction_date.clone())),
            (
                "bank_name",
                Php::Str(json_logic::lowercase(self.bank_name.unwrap_or_default())),
            ),
            (
                "account_name",
                Php::Str(json_logic::lowercase(php_trim(self.account_name.unwrap_or_default()))),
            ),
            (
                "category",
                self.category.map_or(Php::Null, |name| Php::Str(name.to_owned())),
            ),
            ("notes", text(self.notes)),
            ("creditor_name", text(self.creditor_name)),
            ("debtor_name", text(self.debtor_name)),
        ])
    }
}

/// Whether a recognition rule in the format of `rules_json` matches the transaction, reading only
/// the relations it has loaded: `ruleMatches(new AutomationRule(['rules_json' => …]))`, as the
/// forecast matcher asks it.
#[must_use]
pub fn conditions_hold(rules_json: &serde_json::Value, transaction: &Transaction) -> bool {
    json_logic::holds(
        &json_logic::normalize(rules_json.into()),
        &transaction_data(transaction),
    )
}

fn transaction_data(transaction: &Transaction) -> Php {
    RuleInput::of(transaction).data()
}

/// `trim()`'s default characters.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// `trim(preg_replace('/\s+/', ' ', $text))`, whose `\s` is ASCII whitespace.
fn collapse_whitespace(text: &str) -> String {
    let mut collapsed = String::with_capacity(text.len());
    let mut in_space = false;
    for character in text.chars() {
        if matches!(character, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r') {
            in_space = true;
            continue;
        }
        if in_space {
            collapsed.push(' ');
            in_space = false;
        }
        collapsed.push(character);
    }
    if in_space {
        collapsed.push(' ');
    }

    php_trim(&collapsed).to_owned()
}

/// Whether the note is already part of the transaction's notes.
fn note_already_present(notes: &str, note: &str) -> bool {
    notes.contains(note)
}

/// The notes with the rule's note appended on a line of its own, `None` when they hold it.
fn appended_note(notes: Option<&str>, note: &str) -> Option<String> {
    let existing = notes.unwrap_or_default();
    if note_already_present(existing, note) {
        return None;
    }

    Some(if existing.is_empty() || existing == "0" {
        note.to_owned()
    } else {
        format!("{existing}\n{note}")
    })
}

/// The rule's note, unless it is one PHP reads as false.
fn rule_note(rule: &AutomationRule) -> Option<&str> {
    rule.action_note
        .as_deref()
        .filter(|note| !note.is_empty() && *note != "0")
}

/// `AutomationRuleService`, holding each user's rules for its lifetime, as one instance serves a
/// request or a job: rules created meanwhile aren't seen.
#[derive(Default)]
pub struct AutomationRuleService {
    rules_by_user: HashMap<Uuid, std::sync::Arc<Vec<Rule>>>,
}

impl AutomationRuleService {
    async fn rules_for_user(&mut self, user_id: Uuid) -> laravel::Result<std::sync::Arc<Vec<Rule>>> {
        if let Some(rules) = self.rules_by_user.get(&user_id) {
            return Ok(rules.clone());
        }

        let rules = AutomationRule::query()
            .filter(AutomationRule::user_id.eq(user_id) & AutomationRule::not_deleted())
            .with(AutomationRule::labels)
            .order_by(AutomationRule::priority)
            .get()
            .await?;
        let rules = std::sync::Arc::new(rules.into_iter().map(Rule::new).collect::<Vec<_>>());
        self.rules_by_user.insert(user_id, rules.clone());

        Ok(rules)
    }

    /// Applies the user's first matching rule, by priority, to the transaction: `applyRules`.
    /// Returns whether it changed something budget membership depends on, after queueing the
    /// budget reassignment unless `reassign_budgets` is off (a caller batching it itself).
    ///
    /// # Errors
    ///
    /// Fails when the rules or the transaction's relations can't be read, or the changes written.
    pub async fn apply_rules(
        &mut self,
        transaction: &mut Transaction,
        reassign_budgets: bool,
    ) -> laravel::Result<bool> {
        let rules = self.rules_for_user(transaction.user_id).await?;
        if rules.is_empty() {
            return Ok(false);
        }

        load_missing(transaction).await?;
        let data = transaction_data(transaction);
        let Some(rule) = rules.iter().find(|rule| json_logic::holds(&rule.conditions, &data)) else {
            return Ok(false);
        };

        let affects_budgets = apply_actions(transaction, rule).await?;
        if affects_budgets && reassign_budgets {
            ReassignTransactionsToBudgets {
                transaction_ids: vec![transaction.id],
                notify: true,
            }
            .dispatch()
            .await?;
        }

        Ok(affects_budgets)
    }
}

/// `loadMissing(['account.bank', 'category'])`.
async fn load_missing(transaction: &mut Transaction) -> laravel::Result<()> {
    let rows = std::slice::from_mut(transaction);
    let bank_loaded = rows[0]
        .account
        .try_loaded()
        .is_some_and(|account| account.bank.try_loaded().is_some());
    if !bank_loaded {
        rows.load(Transaction::account.with(Account::bank)).await?;
    }
    if rows[0].category.try_loaded().is_none() {
        rows.load(Transaction::category).await?;
    }

    Ok(())
}

/// Writes a matched rule's actions on one transaction (`applyActions`), quietly: no
/// `TransactionUpdated`. Returns whether the category or the labels changed; the note doesn't
/// move a transaction between budgets.
async fn apply_actions(transaction: &mut Transaction, rule: &Rule) -> laravel::Result<bool> {
    let mut affects_budgets = false;
    let new_category = rule
        .rule
        .action_category_id
        .filter(|category_id| transaction.category_id != Some(*category_id));
    let new_notes = rule_note(&rule.rule).and_then(|note| appended_note(transaction.notes.as_deref(), note));

    if new_category.is_some() || new_notes.is_some() {
        let mut changes = transaction.update();
        if let Some(category_id) = new_category {
            changes = changes
                .category_id(Some(category_id))
                .category_source(Some(CategorySource::Rule))
                .categorized_by_rule_id(Some(rule.rule.id));
            affects_budgets = true;
        }
        if let Some(notes) = new_notes {
            changes = changes.notes(Some(notes));
        }
        changes.quietly().await?;
    }

    let label_ids = rule.assignable_label_ids();
    if !label_ids.is_empty() {
        let linked: Vec<Uuid> = db::table("label_transaction")
            .filter(db::col("transaction_id").eq(transaction.id))
            .pluck("label_id")
            .await?;
        let missing: Vec<Uuid> = label_ids.into_iter().filter(|id| !linked.contains(id)).collect();
        if !missing.is_empty() {
            transaction.attach_labels(missing).await?;
            affects_budgets = true;
        }
    }

    Ok(affects_budgets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_collapses_as_php_does() {
        assert_eq!(collapse_whitespace("  grocery \t\n store  "), "grocery store");
        assert_eq!(appended_note(Some("0"), "x"), Some("x".to_owned()));
        assert_eq!(appended_note(Some("a x b"), "x"), None);
        assert_eq!(appended_note(Some("a"), "x"), Some("a\nx".to_owned()));
    }
}
