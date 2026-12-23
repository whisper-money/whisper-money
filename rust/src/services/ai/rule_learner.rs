//! `App\Services\Ai\AiRuleLearner`: the deterministic rules behind AI categorization.
//!
//! - Tier 2 ([`RuleLearner::learn`]): a confident, unambiguous categorization keyed on its merchant
//!   becomes an ai-owned rule, so the merchant's next transactions are categorized for free.
//! - Corrections ([`RuleLearner::learn_from_correction`]): a user correcting an AI categorization
//!   becomes a correction-owned rule keyed on the merchant, or else on the description's distinctive
//!   tokens, so the same mistake isn't made again.
//!
//! A user's rules for one category and origin live in one rule whose clauses are OR'd; a new key
//! is appended to it. A user's own rule is never touched, and a new ai or correction rule goes last,
//! so the user's rules win.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::config::ai::{AiCategorization, AiSuggestions};
use crate::enums::RuleOrigin;
use crate::models::concerns::SoftDeletes;
use crate::models::{AutomationRule, Category, Transaction};
use crate::services::ai::categorization::CategorizationOutcome;
use crate::services::ai::matcher::{self, Field, Operator, TokenCondition};
use crate::services::description_tokenizer;
use crate::support::php_str;

/// A lone description token shorter than this is a generic banking abbreviation ("suc") that
/// matches broadly as a substring; two or more tokens are specific enough whatever their length.
pub const MIN_SOLE_TOKEN_LENGTH: usize = 5;

/// Each merchant in a title is cut to this, as some banks put the whole statement line in it.
const MAX_TOKEN_LABEL_LENGTH: usize = 40;

const MAX_CATEGORY_LABEL_LENGTH: usize = 60;

const MERCHANT_FIELDS: [Field; 2] = [Field::CreditorName, Field::DebtorName];

#[derive(db::FromRow)]
struct SourceText {
    source_text: String,
}

/// A user's description corpus (the texts as they arrived, which rules match on): in how many
/// descriptions each token appears, and how many there are.
struct Corpus {
    frequency: HashMap<String, usize>,
    count: usize,
}

/// One learner serves one request or job, like the PHP instance resolved fresh for each: it keeps
/// each user's description corpus for its lifetime, as descriptions don't change while a bulk
/// correction moves categories.
#[derive(Default)]
pub struct RuleLearner {
    corpus_by_user: HashMap<Uuid, Corpus>,
}

impl RuleLearner {
    /// Learns an ai rule from a confident, unambiguous categorization of a transaction with a
    /// merchant, and links the transaction to it: `learn()`.
    ///
    /// # Errors
    ///
    /// Fails when the rules or the transaction can't be read or written.
    pub async fn learn(&mut self, outcome: &mut CategorizationOutcome) -> laravel::Result<Option<AutomationRule>> {
        if !outcome.merchant_unambiguous || outcome.confidence < rule_confidence() {
            return Ok(None);
        }
        let Some((field, token)) = merchant_key(&outcome.transaction) else {
            return Ok(None);
        };

        let user_id = outcome.transaction.user_id;
        let mut rule = match existing_rule(user_id, outcome.category_id, RuleOrigin::Ai).await? {
            Some(rule) => rule,
            None => create_rule(user_id, outcome.category_id, RuleOrigin::Ai).await?,
        };
        append_clause(&mut rule, merchant_clause(field, &token)).await?;

        // `saveQuietly()`: no model events, `updated_at` still moves.
        update!(&mut outcome.transaction {
            categorized_by_rule_id: Some(rule.id),
        })
        .await?;

        Ok(Some(rule))
    }

    /// Learns the user's correction of a transaction as a rule moving the like of it to
    /// `to_category_id` from now on, keyed on its merchant or else on its description's distinctive
    /// tokens: `learnFromCorrection()`. A key lives in one correction rule, so a change of mind moves
    /// it. Nothing is learned for a move to uncategorized, without a usable key, or for a description
    /// rule that would catch too much.
    ///
    /// # Errors
    ///
    /// Fails when the rules or the transactions can't be read or written.
    pub async fn learn_from_correction(
        &mut self,
        transaction: &Transaction,
        to_category_id: Option<Uuid>,
    ) -> laravel::Result<Option<AutomationRule>> {
        let Some(to_category_id) = to_category_id else {
            return Ok(None);
        };
        let Some(clause) = self.correction_clause(transaction).await? else {
            return Ok(None);
        };

        release_clause_from_other_correction_rules(transaction.user_id, to_category_id, &clause).await?;
        let mut rule = match existing_rule(transaction.user_id, to_category_id, RuleOrigin::Correction).await? {
            Some(rule) => rule,
            None => create_rule(transaction.user_id, to_category_id, RuleOrigin::Correction).await?,
        };
        append_clause(&mut rule, clause).await?;

        Ok(Some(rule))
    }

    /// Takes the transaction's merchant out of every one of the user's ai rules, whichever labeled
    /// it, so none can out-rank the correction: `forgetFromAiRules()`.
    ///
    /// # Errors
    ///
    /// Fails when the rules can't be read or written.
    pub async fn forget_from_ai_rules(&self, transaction: &Transaction) -> laravel::Result<()> {
        let rules = AutomationRule::query()
            .filter(
                AutomationRule::user_id.eq(transaction.user_id)
                    & AutomationRule::of_origin(RuleOrigin::Ai)
                    & AutomationRule::not_deleted(),
            )
            .get()
            .await?;
        for rule in rules {
            forget(rule, transaction).await?;
        }

        Ok(())
    }

    async fn correction_clause(&mut self, transaction: &Transaction) -> laravel::Result<Option<Value>> {
        if let Some((field, token)) = merchant_key(transaction) {
            return Ok(Some(merchant_clause(field, &token)));
        }

        self.description_clause(transaction).await
    }

    /// An AND of "description contains" over the description's distinctive tokens, unless a lone
    /// token is too short or the rule would catch too many uncategorized transactions.
    async fn description_clause(&mut self, transaction: &Transaction) -> laravel::Result<Option<Value>> {
        let tokens = self.distinctive_description_tokens(transaction).await?;
        if tokens.is_empty() || (tokens.len() == 1 && tokens[0].chars().count() < MIN_SOLE_TOKEN_LENGTH) {
            return Ok(None);
        }
        if is_overbroad(transaction.user_id, &tokens).await? {
            return Ok(None);
        }

        let mut clauses: Vec<Value> = tokens
            .iter()
            .map(|token| json!({ "in": [token, { "var": "description" }] }))
            .collect();

        Ok(Some(if clauses.len() == 1 {
            clauses.remove(0)
        } else {
            json!({ "and": clauses })
        }))
    }

    async fn distinctive_description_tokens(&mut self, transaction: &Transaction) -> laravel::Result<Vec<String>> {
        let corpus = match self.corpus_by_user.entry(transaction.user_id) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let descriptions: Vec<String> = db::table("transactions")
                    .filter(Transaction::user_id.eq(transaction.user_id) & Transaction::not_deleted())
                    .select((db::raw!("COALESCE(source_description, description)").alias("source_text"),))
                    .get::<SourceText>()
                    .await?
                    .into_iter()
                    .map(|row| row.source_text)
                    .collect();
                entry.insert(Corpus {
                    frequency: description_tokenizer::document_frequency(descriptions.iter().map(String::as_str)),
                    count: descriptions.len(),
                })
            }
        };
        #[allow(clippy::cast_precision_loss)]
        let threshold = corpus.count as f64 * laravel::config().section::<AiSuggestions>().noise_token_fraction;

        Ok(description_tokenizer::distinctive_tokens(
            transaction.source_text(),
            &corpus.frequency,
            threshold,
        ))
    }
}

fn rule_confidence() -> f64 {
    laravel::config().section::<AiCategorization>().rule_confidence
}

/// Whether a description rule over these tokens would catch more than `overbroad_fraction` of the
/// user's uncategorized transactions.
async fn is_overbroad(user_id: Uuid, tokens: &[String]) -> laravel::Result<bool> {
    let total = matcher::total(user_id).await?;
    if total == 0 {
        return Ok(false);
    }

    let conditions: Vec<TokenCondition> = tokens
        .iter()
        .map(|token| TokenCondition {
            field: Field::Description,
            operator: Operator::Contains,
            token: token.clone(),
        })
        .collect();
    let matching = matcher::count_matching_all(user_id, &conditions).await?;

    #[allow(clippy::cast_precision_loss)]
    let fraction = matching as f64 / total as f64;

    Ok(fraction > laravel::config().section::<AiSuggestions>().overbroad_fraction)
}

/// The first merchant field the transaction fills, normalized: `[field, token]`.
fn merchant_key(transaction: &Transaction) -> Option<(Field, String)> {
    MERCHANT_FIELDS.into_iter().find_map(|field| {
        let value = normalize(field.value_of(transaction));
        (!value.is_empty()).then_some((field, value))
    })
}

fn merchant_clause(field: Field, token: &str) -> Value {
    json!({ "==": [{ "var": field.column() }, token] })
}

async fn existing_rule(
    user_id: Uuid,
    category_id: Uuid,
    origin: RuleOrigin,
) -> laravel::Result<Option<AutomationRule>> {
    AutomationRule::query()
        .filter(
            AutomationRule::user_id.eq(user_id)
                & AutomationRule::action_category_id.eq(category_id)
                & AutomationRule::of_origin(origin)
                & AutomationRule::not_deleted(),
        )
        .first()
        .await
}

/// A new, empty rule of `origin` placed after every other rule of the user.
async fn create_rule(user_id: Uuid, category_id: Uuid, origin: RuleOrigin) -> laravel::Result<AutomationRule> {
    let last_priority: Option<i32> = AutomationRule::query()
        .filter(AutomationRule::user_id.eq(user_id) & AutomationRule::not_deleted())
        .max(AutomationRule::priority)
        .await?;

    create!(AutomationRule {
        user_id: user_id,
        title: title(category_id, &[]).await?,
        priority: last_priority.unwrap_or(0) + 1,
        origin: origin,
        rules_json: json!([]),
        action_category_id: Some(category_id),
    })
    .await
}

/// Keeps a key in one correction rule: drops the clause from the user's correction rules of other
/// categories, deleting one left empty.
async fn release_clause_from_other_correction_rules(
    user_id: Uuid,
    keep_category_id: Uuid,
    clause: &Value,
) -> laravel::Result<()> {
    let rules = AutomationRule::query()
        .filter(
            AutomationRule::user_id.eq(user_id)
                & AutomationRule::action_category_id.ne(keep_category_id)
                & AutomationRule::of_origin(RuleOrigin::Correction)
                & AutomationRule::not_deleted(),
        )
        .get()
        .await?;
    for rule in rules {
        let clauses = clauses(&rule.rules_json);
        let remaining: Vec<Value> = clauses.iter().filter(|existing| *existing != clause).cloned().collect();
        if remaining.len() != clauses.len() {
            keep_clauses(rule, remaining).await?;
        }
    }

    Ok(())
}

/// Drops the transaction's merchants from an ai rule, deleting the rule when nothing is left:
/// `forget()`.
async fn forget(rule: AutomationRule, transaction: &Transaction) -> laravel::Result<()> {
    let tokens: Vec<String> = MERCHANT_FIELDS
        .into_iter()
        .map(|field| normalize(field.value_of(transaction)))
        .filter(|token| !token.is_empty())
        .collect();
    if tokens.is_empty() {
        return Ok(());
    }

    let clauses = clauses(&rule.rules_json);
    let remaining: Vec<Value> = clauses
        .iter()
        .filter(|clause| {
            !clause
                .get("==")
                .and_then(|operands| operands.get(1))
                .and_then(Value::as_str)
                .is_some_and(|token| tokens.iter().any(|forgotten| forgotten == token))
        })
        .cloned()
        .collect();
    if remaining.len() == clauses.len() {
        return Ok(());
    }

    keep_clauses(rule, remaining).await
}

/// Writes what is left of a rule's clauses, or soft-deletes it when nothing is.
async fn keep_clauses(mut rule: AutomationRule, remaining: Vec<Value>) -> laravel::Result<()> {
    if remaining.is_empty() {
        return update!(rule {
            deleted_at: Some(laravel::now().timestamp()),
        })
        .await;
    }

    write_clauses(&mut rule, remaining).await
}

/// Appends a clause to the rule's OR set, unless an identical one is there.
async fn append_clause(rule: &mut AutomationRule, clause: Value) -> laravel::Result<()> {
    let mut clauses = clauses(&rule.rules_json);
    if clauses.contains(&clause) {
        return Ok(());
    }
    clauses.push(clause);

    write_clauses(rule, clauses).await
}

async fn write_clauses(rule: &mut AutomationRule, mut clauses: Vec<Value>) -> laravel::Result<()> {
    let category_id = rule.action_category_id.unwrap_or_default();
    let title = title(category_id, &labels(&clauses)).await?;
    let rules_json = if clauses.len() == 1 {
        clauses.remove(0)
    } else {
        json!({ "or": clauses })
    };

    update!(rule {
        rules_json: rules_json,
        title: title,
    })
    .await
}

/// A rule's clauses as a flat list, whether it is one clause or an OR of several: `clauses()`. An
/// empty or non-array value (a double-encoded legacy payload) has none.
fn clauses(rules_json: &Value) -> Vec<Value> {
    match rules_json {
        Value::Object(map) if map.is_empty() => Vec::new(),
        Value::Object(map) => match map.get("or") {
            Some(Value::Array(clauses)) => clauses.clone(),
            Some(Value::Object(clauses)) => clauses.values().cloned().collect(),
            _ => vec![rules_json.clone()],
        },
        Value::Array(items) if items.is_empty() => Vec::new(),
        Value::Array(_) => vec![rules_json.clone()],
        _ => Vec::new(),
    }
}

/// A readable token per clause for the title: a merchant's value, a "contains" needle, or the
/// needles of an AND joined with " + ".
fn labels(clauses: &[Value]) -> Vec<String> {
    clauses.iter().filter_map(label).collect()
}

fn label(clause: &Value) -> Option<String> {
    if let Some(operands) = clause.get("==") {
        return operands.get(1).and_then(Value::as_str).map(str::to_owned);
    }
    if let Some(operands) = clause.get("in") {
        return operands.get(0).and_then(Value::as_str).map(str::to_owned);
    }
    let parts: Vec<&str> = match clause.get("and") {
        Some(Value::Array(subclauses)) => subclauses.iter().collect::<Vec<_>>(),
        Some(Value::Object(subclauses)) => subclauses.values().collect(),
        _ => return None,
    }
    .into_iter()
    .filter_map(|subclause| {
        subclause
            .get("in")
            .and_then(|operands| operands.get(0))
            .and_then(Value::as_str)
    })
    .collect();

    (!parts.is_empty()).then(|| parts.join(" + "))
}

/// "Merchant, Merchant → Category", three merchants at most, or "Category (AI)" without any.
async fn title(category_id: Uuid, tokens: &[String]) -> laravel::Result<String> {
    let name: Option<String> = Category::query()
        .filter(Category::id.eq(category_id) & Category::not_deleted())
        .value(Category::name)
        .await?;
    let category = php_str::limit(name.as_deref().unwrap_or_default(), MAX_CATEGORY_LABEL_LENGTH, "…");

    if tokens.is_empty() {
        return Ok(php_str::trim(&format!("{category} (AI)")).to_owned());
    }

    let mut label = tokens
        .iter()
        .take(3)
        .map(|token| php_str::limit(&php_str::title(token), MAX_TOKEN_LABEL_LENGTH, "…"))
        .collect::<Vec<_>>()
        .join(", ");
    if tokens.len() > 3 {
        label.push('…');
    }

    Ok(php_str::trim(&format!("{label} → {category}")).to_owned())
}

/// Lowercased, whitespace runs folded to one space, trimmed.
fn normalize(value: &str) -> String {
    php_str::collapse_whitespace(&value.to_lowercase())
}
