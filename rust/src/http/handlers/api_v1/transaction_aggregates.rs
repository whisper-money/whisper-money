//! `AnalyticsController::aggregate`, with `AggregateTransactionsRequest` and
//! `TransactionAggregateResource`: the caller's own transactions of a space, added up per bucket.

use laravel::prelude::*;
use serde_json::{Value, json};

use super::categories::TYPES;
use super::input::{self, ApiInput, Rule, Validator, date_format, on_or_after_from};
use super::{Owned, found_in_space, id_values, in_space, sent_ids, space_for_lookups, space_of};
use crate::models::User;
use crate::rules::{boolean_input, strict_day};
use crate::services::transaction_aggregator::{
    self, BUCKET_COLUMNS, DIMENSIONS, MAX_DIMENSIONS, MAX_IDS, METRICS, Parameters, TIME_DIMENSIONS,
};

/// The fields that also take a comma-separated list (`group_by=month,category`).
const LIST_PARAMETERS: [&str; 6] = [
    "group_by",
    "metrics",
    "types",
    "category_ids",
    "label_ids",
    "account_ids",
];

/// The fields listing ids, looked up in the space as `ChecksIdsInSpace` does.
const LOOKUPS: [(&str, Owned); 3] = [
    ("category_ids", Owned::Categories),
    ("label_ids", Owned::Labels),
    ("account_ids", Owned::Accounts),
];

/// The caller's own transactions of the space between two days, added up per currency, or per
/// bucket of up to two dimensions (at most one a period), with the periods nothing was booked in
/// as zeros.
// @parity route:GET /api/v1/analytics/aggregate
// @parity form-request:App\Http\Requests\Api\V1\AggregateTransactionsRequest
// @parity api-resource:App\Http\Resources\V1\TransactionAggregateResource
pub async fn index(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let mut input = ApiInput::query(&request);
    normalize(&mut input);

    let space = space_for_lookups(&LOOKUPS, &mut user, &input).await?;
    let found = found_in_space(&LOOKUPS, &user, space.as_ref(), &input).await?;
    validate(&input, Some(&found))?;

    let space = match space {
        Some(space) => space,
        None => space_of(&mut user, &input).await?,
    };
    let mut aggregate = transaction_aggregator::aggregate(&user, &space, &parameters(&input)).await?;
    for bucket in aggregate["buckets"].as_array_mut().into_iter().flatten() {
        *bucket = shown(bucket);
    }

    Ok(Json(json!({ "data": aggregate })))
}

/// `AggregateBucketResource`: the columns the bucket has, in a fixed order.
// @parity api-resource:App\Http\Resources\V1\AggregateBucketResource
fn shown(bucket: &Value) -> Value {
    BUCKET_COLUMNS
        .iter()
        .chain(METRICS.iter())
        .filter_map(|column| Some(((*column).to_owned(), bucket.get(*column)?.clone())))
        .collect()
}

/// `TransactionAggregator::normalize`: a list sent as a comma-separated string split into one, and
/// a `true` or `false` string read as the boolean.
pub(crate) fn normalize(input: &mut ApiInput) {
    for field in LIST_PARAMETERS {
        if let Some(Value::String(text)) = input.get(field) {
            let items: Vec<Value> = text
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(|item| Value::String(item.to_owned()))
                .collect();
            input.merge(field, Value::Array(items));
        }
    }

    if let Some(Value::String(text)) = input.get("include_subcategories") {
        let lowered = text.to_lowercase();
        if lowered == "true" || lowered == "false" {
            input.merge("include_subcategories", Value::Bool(lowered == "true"));
        }
    }
}

/// `TransactionAggregator::rules`, with the ids checked among the `found` ones of the space.
/// Without them (the MCP tool, which checks its own) any text passes for an id.
pub(crate) fn validate(input: &ApiInput, found: Option<&[Vec<String>; 3]>) -> laravel::Result<()> {
    let ids = [Rule::Sometimes, Rule::Array, Rule::Max(MAX_IDS)];
    let among = |position: usize, value: &Value| {
        found.and_then(|found| in_space(&found[position], LOOKUPS[position].1.noun())(value))
    };
    let category_in_space = |value: &Value| among(0, value);
    let label_in_space = |value: &Value| among(1, value);
    let account_in_space = |value: &Value| among(2, value);
    let after_from = |value: &Value| on_or_after_from(value, input.get("from"));

    Validator::new(input)
        .field(
            "group_by",
            &[
                Rule::Sometimes,
                Rule::Array,
                Rule::Max(MAX_DIMENSIONS),
                Rule::Check(&one_time_dimension),
            ],
        )
        .field("metrics", &[Rule::Sometimes, Rule::Array, Rule::Min(1)])
        .field(
            "from",
            &[
                Rule::Required,
                Rule::Check(&date_format),
                Rule::Check(&input::storable_date),
            ],
        )
        .field(
            "to",
            &[
                Rule::Required,
                Rule::Check(&date_format),
                Rule::Check(&input::storable_date),
                Rule::Check(&after_from),
            ],
        )
        .field("category_ids", &ids)
        .field("include_subcategories", &[Rule::Sometimes, Rule::Boolean])
        .field("label_ids", &ids)
        .field("account_ids", &ids)
        .field("types", &[Rule::Sometimes, Rule::Array])
        .field("query", &[Rule::Sometimes, Rule::String, Rule::Max(200)])
        // Laravel validates the items a wildcard reaches after every plain field.
        .items(
            "group_by",
            &[
                Rule::String,
                Rule::Distinct { ignore_case: false },
                Rule::OneOf(&DIMENSIONS),
            ],
        )
        .items(
            "metrics",
            &[
                Rule::String,
                Rule::Distinct { ignore_case: false },
                Rule::OneOf(&METRICS),
            ],
        )
        .items("category_ids", &[Rule::String, Rule::Check(&category_in_space)])
        .items("label_ids", &[Rule::String, Rule::Check(&label_in_space)])
        .items("account_ids", &[Rule::String, Rule::Check(&account_in_space)])
        .items(
            "types",
            &[Rule::String, Rule::Distinct { ignore_case: false }, Rule::OneOf(TYPES)],
        )
        .finish()
}

/// At most one of the dimensions may be a period: grouping a day by its month adds nothing.
fn one_time_dimension(value: &Value) -> Option<String> {
    let periods = id_values(Some(value))
        .iter()
        .filter(|dimension| dimension.as_str().is_some_and(|name| TIME_DIMENSIONS.contains(&name)))
        .count();

    (periods > 1).then(|| "Group by at most one period: day, week, month or year.".to_owned())
}

/// The validated input as the aggregator reads it.
pub(crate) fn parameters(input: &ApiInput) -> Parameters {
    let texts = |field: &str| -> Option<Vec<String>> {
        input.get(field).map(|items| {
            id_values(Some(items))
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
    };
    let day = |field: &str| input.text(field).and_then(strict_day).unwrap_or_default();
    let include_subcategories = match input.get("include_subcategories") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(flag)) => *flag,
        Some(value) => boolean_input(&input::cast_to_string(value)),
    };

    Parameters {
        group_by: texts("group_by").unwrap_or_default(),
        metrics: texts("metrics"),
        from: day("from"),
        to: day("to"),
        category_ids: sent_ids(input.get("category_ids")),
        include_subcategories,
        label_ids: sent_ids(input.get("label_ids")),
        account_ids: sent_ids(input.get("account_ids")),
        types: texts("types").unwrap_or_default(),
        query: input.text("query").unwrap_or_default().to_owned(),
    }
}
