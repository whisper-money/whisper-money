//! `App\Services\Ai\ApplyRuleSuggestions`: turns the suggestion groups a user accepted into
//! automation rules, one OR rule per group, and during onboarding files what they match right away.

use laravel::db;
use laravel::model::{ModelList, create};
use laravel::str::Uuid;
use serde::Serialize;
use serde_json::{Value, json};

use crate::enums::{CategoryCashflowDirection, CategoryType};
use crate::models::concerns::SoftDeletes;
use crate::models::{AutomationRule, Category, Transaction, User};
use crate::services::ai::matcher::{self, Operator, TokenCondition};
use crate::services::automation_rules::applier;
use crate::support::php_str;

/// One accepted group: the values it matches on, OR-ed, and the category they file into.
#[derive(Clone, Debug)]
pub struct AcceptedGroup {
    pub conditions: Vec<TokenCondition>,
    pub target: CategoryTarget,
    pub confidence: f64,
}

/// Where a group files: an existing category, or a new top-level one.
#[derive(Clone, Debug)]
pub enum CategoryTarget {
    Existing(Uuid),
    New {
        name: String,
        direction: CategoryCashflowDirection,
    },
}

/// What accepting did: `{rules_created, transactions_categorized}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub rules_created: usize,
    pub transactions_categorized: usize,
}

/// `apply()`: creates a rule per group with conditions, the narrower ones (fewer matches, then
/// more confidence) first, so the more specific rule gets the lower priority and wins an overlap.
/// With `apply_to_existing`, each rule also files the uncategorized transactions it matches.
///
/// # Errors
///
/// Fails when the rules, categories or transactions can't be read or written.
pub async fn apply(user: &User, groups: Vec<AcceptedGroup>, apply_to_existing: bool) -> laravel::Result<Summary> {
    let mut ranked = Vec::new();
    for group in groups.into_iter().filter(|group| !group.conditions.is_empty()) {
        let match_count = matcher::count_matching_any(user.id, &group.conditions).await?;
        ranked.push((match_count, group));
    }
    ranked
        .sort_by(|(a_count, a), (b_count, b)| a_count.cmp(b_count).then_with(|| b.confidence.total_cmp(&a.confidence)));

    let mut priority = AutomationRule::query()
        .filter(AutomationRule::user_id.eq(user.id) & AutomationRule::not_deleted())
        .max(AutomationRule::priority)
        .await?
        .unwrap_or(0);
    let mut summary = Summary::default();
    for (_, group) in ranked {
        priority += 1;
        let rule = db::transaction(async |_| create_rule(user, &group, priority).await).await?;
        summary.rules_created += 1;

        if apply_to_existing {
            let mut matches = matcher::matching_any(user.id, &group.conditions, None).await?;
            if !matches.is_empty() {
                matches.load(Transaction::labels).await?;
                let rule = applier::loaded(rule).await?;
                summary.transactions_categorized +=
                    applier::apply_rule_actions_to_transactions(&matches, &rule, false).await?;
            }
        }
    }

    Ok(summary)
}

async fn create_rule(user: &User, group: &AcceptedGroup, priority: i32) -> laravel::Result<AutomationRule> {
    let category_id = resolve_category_id(user, group).await?;

    create!(AutomationRule {
        user_id: user.id,
        title: title(&group.conditions, category_id).await?,
        priority: priority,
        rules_json: rules_json(&group.conditions),
        action_category_id: Some(category_id),
    })
    .await
}

/// The rule's category: the existing one proposed, or a new top-level one, found by name first.
async fn resolve_category_id(user: &User, group: &AcceptedGroup) -> laravel::Result<Uuid> {
    let (name, direction) = match &group.target {
        CategoryTarget::Existing(category_id) => return Ok(*category_id),
        CategoryTarget::New { name, direction } => (name, *direction),
    };

    let existing = Category::query()
        .filter(
            Category::user_id.eq(user.id)
                & Category::parent_id.is_null()
                & Category::name.eq(name.as_str())
                & Category::not_deleted(),
        )
        .first()
        .await?;
    if let Some(category) = existing {
        return Ok(category.id);
    }

    let category = create!(Category {
        user_id: user.id,
        parent_id: None::<Uuid>,
        name: name,
        r#type: if direction == CategoryCashflowDirection::Inflow {
            CategoryType::Income
        } else {
            CategoryType::Expense
        },
        cashflow_direction: direction,
    })
    .await?;

    Ok(category.id)
}

/// The OR-ed JSON-Logic of the conditions, a single one left flat, as the rule editor writes it.
fn rules_json(conditions: &[TokenCondition]) -> Value {
    let mut clauses: Vec<Value> = conditions
        .iter()
        .map(|condition| {
            let variable = json!({ "var": condition.field.column() });
            match condition.operator {
                Operator::Equals => json!({ "==": [variable, condition.token] }),
                Operator::Contains => json!({ "in": [condition.token, variable] }),
            }
        })
        .collect();

    if clauses.len() == 1 {
        clauses.remove(0)
    } else {
        json!({ "or": clauses })
    }
}

/// `Mercadona, Lidl, Aldi… → Groceries`: the first three tokens, title-cased.
async fn title(conditions: &[TokenCondition], category_id: Uuid) -> laravel::Result<String> {
    let category_name = Category::query()
        .filter(Category::id.eq(category_id) & Category::not_deleted())
        .first()
        .await?
        .map(|category| category.name)
        .unwrap_or_default();

    let tokens: Vec<String> = conditions
        .iter()
        .map(|condition| php_str::title(&condition.token))
        .collect();
    let mut label = tokens.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if tokens.len() > 3 {
        label.push('…');
    }

    Ok(php_str::trim(&format!("{label} → {category_name}")).to_owned())
}
