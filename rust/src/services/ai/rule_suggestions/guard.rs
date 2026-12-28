//! `App\Services\Ai\RuleSuggestionGuard`: the model-independent safety layer. A raw suggestion
//! reaches the user only when its token literally matches enough of their uncategorized
//! transactions without matching too many, the model was sure enough, and its category exists and
//! agrees with the direction the money moves in.

use std::collections::HashMap;

use laravel::str::Uuid;
use serde_json::{Map, Value};

use crate::config::ai::AiSuggestions;
use crate::models::Transaction;
use crate::rules::numeric_value;
use crate::services::ai::matcher::{self, Field, Operator, TokenCondition};
use crate::services::ai::rule_learner::MIN_SOLE_TOKEN_LENGTH;
use crate::support::{money, strings, loose_casts};

/// Enough for a token matched whole: a payee that *is* "H&M" is precise.
const MIN_EXACT_TOKEN_LENGTH: usize = 3;

const SAMPLE_LIMIT: usize = 3;

/// How many of the matches are read to tell the direction and pick the samples.
const MATCHES_READ: u64 = 25;

/// A suggestion that passed the guard: the `rule_suggestions` row it becomes.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub group_key: String,
    pub field: Field,
    pub operator: Operator,
    pub token: String,
    pub target: Target,
    pub confidence: f64,
    /// How many uncategorized transactions the token matches.
    pub group_size: u64,
    pub sample_descriptions: Vec<String>,
}

impl Suggestion {
    /// The matcher it is told apart by: two suggestions with one are the same rule.
    fn matcher(&self) -> (Field, Operator, &str) {
        (self.field, self.operator, &self.token)
    }
}

/// The category a suggestion files into.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// One of the user's.
    Existing(Uuid),
    /// One the model proposes, created when the suggestion is accepted.
    New { name: String, direction: String },
}

struct Settings<'a> {
    config: &'a AiSuggestions,
    categories: HashMap<&'a str, &'a Value>,
    total: u64,
}

/// `validate()`: the suggestions worth showing, the most confident one per identical matcher.
///
/// # Errors
///
/// Fails when the transactions can't be read, or, as PHP's `TypeError`, on an answer that is
/// neither an object nor a list.
pub async fn validate(
    user_id: Uuid,
    raw_suggestions: &[Value],
    category_options: &[Value],
) -> laravel::Result<Vec<Suggestion>> {
    let total = matcher::total(user_id).await?;
    if total == 0 {
        return Ok(Vec::new());
    }

    let app_config = laravel::config();
    let settings = Settings {
        config: app_config.section::<AiSuggestions>(),
        categories: category_options
            .iter()
            .filter_map(|option| Some((option["id"].as_str()?, option)))
            .collect(),
        total,
    };
    let mut validated: Vec<Suggestion> = Vec::new();
    for raw in raw_suggestions {
        let empty = Map::new();
        let raw = match raw {
            Value::Object(fields) => fields,
            // A PHP list is an array too, just one without any of the keys read.
            Value::Array(_) => &empty,
            other => return Err(not_an_array(other)),
        };
        let Some(candidate) = validate_one(user_id, raw, &settings).await? else {
            continue;
        };
        match validated.iter_mut().find(|kept| kept.matcher() == candidate.matcher()) {
            Some(kept) if kept.confidence < candidate.confidence => *kept = candidate,
            Some(_) => {}
            None => validated.push(candidate),
        }
    }

    Ok(validated)
}

/// PHP's `TypeError` on `validateOne(array $raw)`, without the path and line it is called from.
fn not_an_array(raw: &Value) -> laravel::Error {
    let given = match raw {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        _ => "string",
    };

    laravel::Error::msg(format!(
        "App\\Services\\Ai\\RuleSuggestionGuard::validateOne(): Argument #2 ($raw) must be of type array, {given} given"
    ))
}

async fn validate_one(
    user_id: Uuid,
    raw: &Map<String, Value>,
    settings: &Settings<'_>,
) -> laravel::Result<Option<Suggestion>> {
    let config = settings.config;
    let field_name = raw.get("match_field").and_then(Value::as_str).unwrap_or_default();
    let operator = if raw.get("match_operator").and_then(Value::as_str) == Some("equals") {
        Operator::Equals
    } else {
        Operator::Contains
    };
    let token = raw.get("match_token").and_then(loose_casts::string).unwrap_or_default();
    let token = strings::trim(&token).to_lowercase();
    let confidence = raw.get("confidence").map_or(0.0, loose_casts::float);

    let Some(field) = Field::parse(field_name) else {
        return Ok(None);
    };
    if token.chars().count() < minimum_token_length(operator) || confidence < config.confidence_floor {
        return Ok(None);
    }

    let condition = TokenCondition {
        field,
        operator,
        token: token.clone(),
    };
    let match_count = matcher::count_matching(user_id, &condition).await?;
    #[allow(clippy::cast_precision_loss, reason = "counts of transactions")]
    let overbroad = match_count as f64 / settings.total as f64 > config.overbroad_fraction;
    if i64::try_from(match_count)? < config.min_group_count.max(1) || overbroad {
        return Ok(None);
    }

    let matches = matcher::matching(user_id, &condition, MATCHES_READ).await?;
    let direction = if matches.iter().map(|transaction| transaction.amount).sum::<i64>() < 0 {
        "outflow"
    } else {
        "inflow"
    };
    let Some(target) = resolve_category(raw, &settings.categories, direction) else {
        return Ok(None);
    };
    let group_key = raw
        .get("group_key")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
        .map_or_else(|| token.clone(), str::to_owned);

    Ok(Some(Suggestion {
        group_key,
        field,
        operator,
        token,
        target,
        confidence: money::round_half_away_to(confidence, 3),
        group_size: match_count,
        sample_descriptions: samples(&matches, field),
    }))
}

/// An existing category of the user (one whose type doesn't contradict the direction), or a new
/// one the model proposes.
fn resolve_category(raw: &Map<String, Value>, categories: &HashMap<&str, &Value>, direction: &str) -> Option<Target> {
    let category_id = raw.get("category_id").and_then(Value::as_str).unwrap_or_default();
    if let Some(category) = categories.get(category_id).filter(|_| !category_id.is_empty()) {
        let category_type = category["type"].as_str().unwrap_or_default();
        if (direction == "outflow" && category_type == "income")
            || (direction == "inflow" && category_type == "expense")
        {
            return None;
        }

        return category_id.parse().ok().map(Target::Existing);
    }

    let new_name = raw
        .get("new_category_name")
        .and_then(loose_casts::string)
        .unwrap_or_default();
    let new_name = strings::trim(&new_name);
    if new_name.is_empty() || new_name.chars().count() > 255 {
        return None;
    }
    let new_direction = match raw.get("new_category_direction").and_then(Value::as_str) {
        Some(proposed @ ("inflow" | "outflow")) => proposed,
        _ => direction,
    };

    Some(Target::New {
        name: new_name.to_owned(),
        direction: new_direction.to_owned(),
    })
}

/// A `contains` token files every future transaction it turns up in, so it answers to the floor
/// the rule learner holds a lone token to; a token matched whole may be shorter.
const fn minimum_token_length(operator: Operator) -> usize {
    match operator {
        Operator::Equals => MIN_EXACT_TOKEN_LENGTH,
        Operator::Contains => MIN_SOLE_TOKEN_LENGTH,
    }
}

/// The first few distinct texts of the matches: the description they arrived with, or the matched
/// field when it is empty or `"0"` (PHP's `?:`). Distinct as `unique()` tells them, loosely: `"10"`
/// and `"1e1"` are one.
fn samples(matches: &[Transaction], field: Field) -> Vec<String> {
    let mut samples: Vec<String> = Vec::new();
    for transaction in matches {
        let text = match transaction.source_text() {
            "" | "0" => field.value_of(transaction),
            description => description,
        };
        let text = strings::trim(text);
        if !text.is_empty() && text != "0" && !samples.iter().any(|sample| loosely_equal(sample, text)) {
            samples.push(text.to_owned());
        }
        if samples.len() == SAMPLE_LIMIT {
            break;
        }
    }

    samples
}

/// PHP's `==` on two strings: numerically when both are numeric.
fn loosely_equal(left: &str, right: &str) -> bool {
    match (numeric_value(left), numeric_value(right)) {
        (Some(left), Some(right)) => left == right,
        _ => left == right,
    }
}
