//! `App\Services\Transactions\TransactionAggregator`: a user's own transactions of a space added
//! up per bucket, grouped by up to two dimensions (at most one a period), for charts.

use std::collections::HashMap;

use indexmap::IndexMap;
use laravel::db::{self, AssertSqlSafe, FromRow, col};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use crate::models::concerns::SoftDeletes;
use crate::models::{Category, Label, Space, Transaction, User};
use crate::space_resolver::owned_in_space;

/// The dimensions that are a period.
pub const TIME_DIMENSIONS: [&str; 4] = ["day", "week", "month", "year"];

/// Every dimension a bucket can be grouped by.
pub const DIMENSIONS: [&str; 8] = ["day", "week", "month", "year", "category", "label", "account", "type"];

/// What can be worked out over a bucket's amounts.
pub const METRICS: [&str; 5] = ["sum", "count", "avg", "min", "max"];

const DEFAULT_METRICS: [&str; 2] = ["sum", "count"];

/// How many dimensions a request may group by.
pub const MAX_DIMENSIONS: i64 = 2;

/// How many ids a filter may list.
pub const MAX_IDS: i64 = 100;

/// The most buckets one answer has: a request that would have more is refused rather than cut
/// short, so a chart never silently misses data.
const MAX_BUCKETS: usize = 1000;

/// A row's type as the cashflow reads it: its category's, or the amount's sign without one.
const TYPE_SQL: &str = "case when categories.id is not null then categories.type when transactions.amount < 0 then 'expense' else 'income' end";

const CURRENCY_SQL: &str = "upper(coalesce(nullif(transactions.currency_code, ''), accounts.currency_code))";

const OWNED_AMOUNT_SQL: &str = "round(transactions.amount * accounts.ownership_percentage / 100)";

/// The columns each dimension comes back as, with the SQL selecting them.
const DIMENSION_COLUMNS: [(&str, &[(&str, &str)]); 8] = [
    (
        "day",
        &[("day", "date_format(transactions.transaction_date, '%Y-%m-%d')")],
    ),
    (
        "week",
        &[(
            "week",
            "date_format(date_sub(transactions.transaction_date, interval weekday(transactions.transaction_date) day), '%Y-%m-%d')",
        )],
    ),
    (
        "month",
        &[("month", "date_format(transactions.transaction_date, '%Y-%m')")],
    ),
    ("year", &[("year", "date_format(transactions.transaction_date, '%Y')")]),
    (
        "category",
        &[("category_id", "categories.id"), ("category_name", "categories.name")],
    ),
    (
        "label",
        &[
            ("label_id", "grouped_labels.label_id"),
            ("label_name", "grouped_labels.label_name"),
        ],
    ),
    (
        "account",
        &[
            ("account_id", "transactions.account_id"),
            ("account_name", "accounts.name"),
        ],
    ),
    ("type", &[("type", TYPE_SQL)]),
];

/// The columns a bucket may have besides its metrics, in the order the resource writes them.
const BUCKET_COLUMNS: [&str; 12] = [
    "day",
    "week",
    "month",
    "year",
    "category_id",
    "category_name",
    "label_id",
    "label_name",
    "account_id",
    "account_name",
    "type",
    "currency",
];

/// What to add up, already validated with every id the caller's own in the space.
#[derive(Default)]
pub struct Parameters {
    pub group_by: Vec<String>,
    pub metrics: Option<Vec<String>>,
    pub from: Date,
    pub to: Date,
    pub category_ids: Vec<Uuid>,
    pub include_subcategories: bool,
    pub label_ids: Vec<Uuid>,
    pub account_ids: Vec<Uuid>,
    pub types: Vec<String>,
    pub query: String,
}

/// Every column a bucket row can have, the ones not asked for coming back null.
#[derive(FromRow)]
struct BucketRow {
    day: Option<String>,
    week: Option<String>,
    month: Option<String>,
    year: Option<String>,
    category_id: Option<String>,
    category_name: Option<String>,
    label_id: Option<String>,
    label_name: Option<String>,
    account_id: Option<String>,
    account_name: Option<String>,
    transaction_type: Option<String>,
    currency: Option<String>,
    sum: Option<i64>,
    count: Option<i64>,
    avg: Option<i64>,
    min: Option<i64>,
    max: Option<i64>,
}

impl BucketRow {
    fn column(&self, name: &str) -> Option<&String> {
        match name {
            "day" => self.day.as_ref(),
            "week" => self.week.as_ref(),
            "month" => self.month.as_ref(),
            "year" => self.year.as_ref(),
            "category_id" => self.category_id.as_ref(),
            "category_name" => self.category_name.as_ref(),
            "label_id" => self.label_id.as_ref(),
            "label_name" => self.label_name.as_ref(),
            "account_id" => self.account_id.as_ref(),
            "account_name" => self.account_name.as_ref(),
            "type" => self.transaction_type.as_ref(),
            "currency" => self.currency.as_ref(),
            _ => None,
        }
    }

    fn metric(&self, name: &str) -> Option<i64> {
        match name {
            "sum" => self.sum,
            "count" => self.count,
            "avg" => self.avg,
            "min" => self.min,
            "max" => self.max,
            _ => None,
        }
    }
}

/// A bucket: its columns (the dimensions', then `currency`) and metrics, in the order the
/// dimensions and metrics were asked for.
type Bucket = IndexMap<String, Value>;

/// The caller's own transactions of the space added up as `parameters` ask (`aggregate`):
/// `{group_by, metrics, from, to, buckets}`.
///
/// # Errors
///
/// Fails with a `group_by` validation error past [`MAX_BUCKETS`] buckets, or when the rows can't
/// be read.
pub async fn aggregate(user: &User, space: &Space, parameters: &Parameters) -> laravel::Result<Value> {
    let metrics: Vec<String> = parameters
        .metrics
        .clone()
        .unwrap_or_else(|| DEFAULT_METRICS.map(str::to_owned).to_vec());
    let time_dimension = parameters
        .group_by
        .iter()
        .find(|dimension| TIME_DIMENSIONS.contains(&dimension.as_str()));
    let periods = match time_dimension {
        Some(dimension) => periods(dimension, parameters.from, parameters.to)?,
        None => Vec::new(),
    };

    let rows: Vec<BucketRow> = query(user, space, parameters, &metrics).await?;
    let mut buckets: Vec<Bucket> = rows
        .iter()
        .map(|row| bucket(row, &parameters.group_by, &metrics))
        .collect();
    if let Some(dimension) = time_dimension {
        buckets = fill_periods(buckets, dimension, &periods, &parameters.group_by, &metrics, user)?;
    }
    if buckets.len() > MAX_BUCKETS {
        return Err(too_many_buckets());
    }

    Ok(json!({
        "group_by": parameters.group_by,
        "metrics": metrics,
        "from": parameters.from.to_string(),
        "to": parameters.to.to_string(),
        "buckets": buckets.iter().map(shown).collect::<Vec<_>>(),
    }))
}

async fn query(
    user: &User,
    space: &Space,
    parameters: &Parameters,
    metrics: &[String],
) -> laravel::Result<Vec<BucketRow>> {
    let category_ids = if parameters.category_ids.is_empty() || !parameters.include_subcategories {
        parameters.category_ids.clone()
    } else {
        Category::expand(user.id, &parameters.category_ids).await?
    };
    let term = (!parameters.query.is_empty()).then(|| format!("%{}%", parameters.query));
    let types = &parameters.types;

    let search = db::all(
        [
            Some(owned_in_space::<Transaction>(user, space) & Transaction::not_deleted()),
            term.map(|term| {
                Transaction::description.like(term.clone())
                    | Transaction::creditor_name.like(term.clone())
                    | Transaction::debtor_name.like(term)
            }),
            (!parameters.account_ids.is_empty()).then(|| Transaction::account_id.is_in(parameters.account_ids.clone())),
            (!category_ids.is_empty()).then(|| Transaction::category_id.is_in(category_ids)),
            (!parameters.label_ids.is_empty())
                .then(|| Transaction::labels.exists_where(Label::id.is_in(parameters.label_ids.clone()))),
            Some(Transaction::transaction_date_within(
                Some(parameters.from),
                Some(parameters.to),
            )),
            Some(Transaction::without_archived_account_activity()),
            (!types.is_empty())
                .then(|| db::Expr::from(db::raw!(AssertSqlSafe(format!("({TYPE_SQL})")))).is_in(types.clone())),
        ]
        .into_iter()
        .flatten(),
    );

    let mut builder = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .left_join(
            "categories",
            col("categories.id").eq(col("transactions.category_id")) & col("categories.deleted_at").is_null(),
        );
    if parameters.group_by.iter().any(|dimension| dimension == "label") {
        builder = builder.left_join(
            db::sub(labels_of_transactions(&parameters.label_ids), "grouped_labels"),
            col("grouped_labels.transaction_id").eq(col("transactions.id")),
        );
    }

    let mut columns: Vec<(&str, &str)> = parameters
        .group_by
        .iter()
        .flat_map(|dimension| columns_of(dimension).iter().copied())
        .collect();
    columns.push(("currency", CURRENCY_SQL));

    let mut select = Vec::new();
    for name in BUCKET_COLUMNS {
        let sql = columns
            .iter()
            .find(|(column, _)| *column == name)
            .map_or("null", |(_, sql)| *sql);
        select.push(db::raw!(AssertSqlSafe(sql.to_owned())).alias(sql_alias(name)));
    }
    for metric in METRICS {
        let sql = if metrics.iter().any(|asked| asked == metric) {
            metric_sql(metric)
        } else {
            "null".to_owned()
        };
        select.push(db::raw!(AssertSqlSafe(format!("cast({sql} as signed)"))).alias(metric));
    }
    builder = builder.filter(search).select(select);

    // Grouped by the expression, not the alias: MySQL reads a bare name in GROUP BY as a column of
    // the joined tables first. Ordered by name rather than id, so a chart lists its series
    // alphabetically.
    for (_, sql) in &columns {
        builder = builder.group_by([db::raw!(AssertSqlSafe((*sql).to_owned()))]);
    }
    for (name, _) in &columns {
        if !name.ends_with("_id") {
            builder = builder.order_by(sql_alias(name));
        }
    }

    builder.limit(MAX_BUCKETS as u64 + 1).get().await
}

/// Every live label of each transaction, one row per pair, narrowed to `label_ids` when the
/// transactions are filtered by label (`labelsOfTransactions`).
fn labels_of_transactions(label_ids: &[Uuid]) -> db::Builder {
    let mut labels = db::table("label_transaction")
        .join("labels", col("labels.id").eq(col("label_transaction.label_id")))
        .filter(col("labels.deleted_at").is_null());
    if !label_ids.is_empty() {
        labels = labels.filter(col("labels.id").is_in(label_ids.to_vec()));
    }

    labels.select([
        "label_transaction.transaction_id",
        "labels.id as label_id",
        "labels.name as label_name",
    ])
}

fn columns_of(dimension: &str) -> &'static [(&'static str, &'static str)] {
    DIMENSION_COLUMNS
        .iter()
        .find(|(name, _)| *name == dimension)
        .map_or(&[], |(_, columns)| *columns)
}

/// The alias a column is selected as: `type` would read as `accounts.type` in places.
fn sql_alias(column: &str) -> &str {
    if column == "type" { "transaction_type" } else { column }
}

fn metric_sql(metric: &str) -> String {
    match metric {
        "count" => "count(*)".to_owned(),
        "avg" => format!("round(avg({OWNED_AMOUNT_SQL}))"),
        "sum" | "min" | "max" => format!("{metric}({OWNED_AMOUNT_SQL})"),
        _ => "null".to_owned(),
    }
}

fn bucket(row: &BucketRow, group_by: &[String], metrics: &[String]) -> Bucket {
    let mut bucket = Bucket::new();
    for dimension in group_by {
        for (column, _) in columns_of(dimension) {
            bucket.insert((*column).to_owned(), json!(row.column(column)));
        }
    }
    bucket.insert("currency".to_owned(), json!(row.currency.clone().unwrap_or_default()));
    for metric in metrics {
        bucket.insert(metric.clone(), json!(row.metric(metric)));
    }

    bucket
}

/// Every period of the range for every series the rows hold (the other dimension's value and the
/// currency), with zeros where there were none (`fillPeriods`). With nothing booked and no other
/// dimension, the periods come back as zeros in the user's currency.
fn fill_periods(
    buckets: Vec<Bucket>,
    time_dimension: &str,
    periods: &[String],
    group_by: &[String],
    metrics: &[String],
    user: &User,
) -> laravel::Result<Vec<Bucket>> {
    let mut series: IndexMap<String, Bucket> = IndexMap::new();
    let mut found: HashMap<(String, String), Bucket> = HashMap::new();
    for bucket in buckets {
        let series_of: Bucket = bucket
            .iter()
            .filter(|(column, _)| column.as_str() != time_dimension && !metrics.contains(column))
            .map(|(column, value)| (column.clone(), value.clone()))
            .collect();
        let key = serde_json::to_string(&series_of)?;
        let period = bucket[time_dimension].as_str().unwrap_or_default().to_owned();
        series.entry(key.clone()).or_insert(series_of);
        found.entry((key, period)).or_insert(bucket);
    }
    if series.is_empty() && group_by.len() == 1 {
        let mut default = Bucket::new();
        default.insert("currency".to_owned(), json!(user.currency_code));
        series.insert("default".to_owned(), default);
    }
    if periods.len() * series.len().max(1) > MAX_BUCKETS {
        return Err(too_many_buckets());
    }

    let mut filled = Vec::new();
    for period in periods {
        for (key, series_of) in &series {
            filled.push(
                found
                    .remove(&(key.clone(), period.clone()))
                    .unwrap_or_else(|| empty_bucket(time_dimension, period, group_by, series_of, metrics)),
            );
        }
    }

    Ok(filled)
}

fn empty_bucket(
    time_dimension: &str,
    period: &str,
    group_by: &[String],
    series_of: &Bucket,
    metrics: &[String],
) -> Bucket {
    let mut bucket = Bucket::new();
    for dimension in group_by {
        for (column, _) in columns_of(dimension) {
            let value = if dimension == time_dimension {
                json!(period)
            } else {
                series_of.get(*column).cloned().unwrap_or(Value::Null)
            };
            bucket.insert((*column).to_owned(), value);
        }
    }
    bucket.insert(
        "currency".to_owned(),
        series_of.get("currency").cloned().unwrap_or(Value::Null),
    );
    for metric in metrics {
        let empty = if metric == "sum" || metric == "count" {
            json!(0)
        } else {
            Value::Null
        };
        bucket.insert(metric.clone(), empty);
    }

    bucket
}

/// Every period of `dimension` the range touches, as its bucket names it: a week by its Monday.
fn periods(dimension: &str, from: Date, to: Date) -> laravel::Result<Vec<String>> {
    let (mut period, step, format) = match dimension {
        "day" => (from, 1.day(), "%Y-%m-%d"),
        "week" => (
            from.saturating_sub(i64::from(from.weekday().to_monday_zero_offset()).days()),
            1.week(),
            "%Y-%m-%d",
        ),
        "month" => (from.first_of_month(), 1.month(), "%Y-%m"),
        _ => (from.first_of_year(), 1.year(), "%Y"),
    };

    let mut periods = Vec::new();
    while period <= to {
        if periods.len() == MAX_BUCKETS {
            return Err(too_many_buckets());
        }
        periods.push(period.strftime(format).to_string());
        // Carbon steps past the year 9999 and the loop ends; a civil date can't.
        let Ok(next) = period.checked_add(step) else {
            break;
        };
        period = next;
    }

    Ok(periods)
}

fn too_many_buckets() -> laravel::Error {
    let mut refusal = InvalidInput::new();
    refusal.add(
        "group_by",
        format!(
            "This aggregation returns more than {MAX_BUCKETS} buckets. Narrow the date range, group by a longer period or by fewer dimensions, or filter the transactions."
        ),
    );

    refusal.into()
}

/// `AggregateBucketResource`: the columns the bucket has, in a fixed order.
// @parity api-resource:App\Http\Resources\V1\AggregateBucketResource
fn shown(bucket: &Bucket) -> Value {
    let mut shown = Map::new();
    for column in BUCKET_COLUMNS.iter().chain(METRICS.iter()) {
        if let Some(value) = bucket.get(*column) {
            shown.insert((*column).to_owned(), value.clone());
        }
    }

    Value::Object(shown)
}
