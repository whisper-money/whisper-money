//! `App\Services\Ai\RuleSuggestionAggregator`: a user's uncategorized transactions folded into a
//! small set of merchant and description groups before anything reaches the model, the cheap,
//! deterministic step that keeps the prompt (and its cost) bounded.

use std::collections::{HashMap, HashSet};

use laravel::db::{self, col};
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::config::ai::AiSuggestions;
use crate::models::Category;
use crate::models::concerns::SoftDeletes;
use crate::services::ai::catalog;
use crate::services::ai::matcher::Field;
use crate::services::description_tokenizer::{self, normalize};
use crate::support::{money, strings};

const SAMPLE_LIMIT: usize = 5;

#[derive(db::FromRow)]
struct Uncategorized {
    source_description: Option<String>,
    description: String,
    creditor_name: Option<String>,
    debtor_name: Option<String>,
    amount: i64,
    currency_code: String,
}

impl Uncategorized {
    /// [`Transaction::source_text`](crate::models::Transaction::source_text).
    fn source_text(&self) -> &str {
        self.source_description.as_deref().unwrap_or(&self.description)
    }
}

struct Group {
    key: String,
    field: Field,
    count: i64,
    amount_sum: f64,
    samples: Vec<String>,
}

/// `groupsFor()`: the groups worth suggesting a rule for, the largest first, each as
/// `{key, field, count, avg_amount, direction, samples}`.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn groups_for(user_id: Uuid) -> laravel::Result<Vec<Value>> {
    // PHP's very query, unordered: MySQL picks its plan, and so the order the groups of each size
    // and their samples appear in, from the columns read.
    let transactions: Vec<Uncategorized> = db::table("transactions")
        .select([
            "id",
            "source_description",
            "description",
            "creditor_name",
            "debtor_name",
            "amount",
            "currency_code",
        ])
        .filter(col("user_id").eq(user_id) & col("category_id").is_null() & col("transactions.deleted_at").is_null())
        .get()
        .await?;
    let app_config = laravel::config();
    let config = app_config.section::<AiSuggestions>();
    let signals: Vec<(Field, &str)> = transactions.iter().map(grouping_signal).collect();
    let frequency = description_tokenizer::document_frequency(
        signals
            .iter()
            .filter(|(field, _)| *field == Field::Description)
            .map(|(_, value)| *value),
    );
    #[allow(clippy::cast_precision_loss, reason = "a count of transactions")]
    let noise_threshold = transactions.len() as f64 * config.noise_token_fraction;

    let mut groups: Vec<Group> = Vec::new();
    let mut by_bucket: HashMap<String, usize> = HashMap::new();
    for (transaction, (field, raw)) in transactions.iter().zip(&signals) {
        let key = match field {
            Field::Description => description_tokenizer::distinctive_tokens(raw, &frequency, noise_threshold).join(" "),
            _ => normalize(raw),
        };
        if key.is_empty() {
            continue;
        }

        let at = *by_bucket.entry(format!("{}|{key}", field.column())).or_insert_with(|| {
            groups.push(Group {
                key,
                field: *field,
                count: 0,
                amount_sum: 0.0,
                samples: Vec::new(),
            });
            groups.len() - 1
        });
        let group = &mut groups[at];
        group.count += 1;
        group.amount_sum += money::to_major(transaction.amount, &transaction.currency_code);
        let sample = normalize(match transaction.source_text() {
            // PHP's `?:`.
            "" | "0" => raw,
            text => text,
        });
        if !sample.is_empty() && group.samples.len() < SAMPLE_LIMIT && !group.samples.contains(&sample) {
            group.samples.push(sample);
        }
    }

    groups.retain(|group| group.count >= config.min_group_count);
    groups.sort_by_key(|group| std::cmp::Reverse(group.count));
    groups.truncate(usize::try_from(config.max_groups_sent).unwrap_or(0));

    Ok(groups
        .into_iter()
        .map(|group| {
            #[allow(clippy::cast_precision_loss, reason = "a count of transactions")]
            let average = group.amount_sum / group.count as f64;
            json!({
                "key": group.key,
                "field": group.field.column(),
                "count": group.count,
                "avg_amount": money::round_half_away_to(average, 2),
                "direction": if average < 0.0 { "outflow" } else { "inflow" },
                "samples": group.samples,
            })
        })
        .collect())
}

/// `categoryOptions()`: every category of the user, in the order MySQL reads them (PHP leaves the
/// query unordered), as `{id, name, path, type, direction, is_leaf}`.
///
/// # Errors
///
/// Fails when the categories can't be read.
pub async fn category_options(user_id: Uuid) -> laravel::Result<Vec<Value>> {
    let categories = Category::query()
        .filter(Category::user_id.eq(user_id) & Category::not_deleted())
        .get()
        .await?;
    let by_id: HashMap<Uuid, &Category> = categories.iter().map(|category| (category.id, category)).collect();
    let parent_ids: HashSet<Uuid> = categories.iter().filter_map(|category| category.parent_id).collect();

    Ok(categories
        .iter()
        .map(|category| {
            json!({
                "id": category.id,
                "name": category.name,
                "path": catalog::path(category, &by_id),
                "type": category.r#type,
                "direction": category.cashflow_direction,
                "is_leaf": !parent_ids.contains(&category.id),
            })
        })
        .collect())
}

/// The field a transaction is grouped by and its value: the creditor, else the debtor, else the
/// description.
fn grouping_signal(transaction: &Uncategorized) -> (Field, &str) {
    if let Some(creditor) = filled(transaction.creditor_name.as_deref()) {
        return (Field::CreditorName, creditor);
    }
    if let Some(debtor) = filled(transaction.debtor_name.as_deref()) {
        return (Field::DebtorName, debtor);
    }

    (Field::Description, transaction.source_text())
}

/// Laravel's `filled()` on a string: set and not blank once trimmed.
fn filled(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !strings::trim(value).is_empty())
}
