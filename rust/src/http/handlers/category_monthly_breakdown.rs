//! `App\Http\Controllers\Api\CategoryMonthlyBreakdownController`: what a category and everything
//! under it took in over the last twelve months, stacked by its richest children, for the
//! category analysis drawer.

use std::collections::HashMap;

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Map, Value, json};

use crate::enums::CategoryType;
use crate::http::handlers::{private, translate};
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, Transaction, User};
use crate::services::category_spending::CategoryTree;
use crate::services::transaction_currency::converted_amounts;
use crate::support::money::round_half_away;

/// The months the chart covers, this one included.
const MONTHS: i32 = 12;

/// The richest children get a segment each; the rest fold into "Other".
const TOP_CHILDREN: usize = 6;

/// Where a row's amount stacks: all of a leaf on one segment; for a parent, its own spending or
/// the child whose subtree the row's category is in.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Segment {
    Leaf,
    Direct,
    Child(Uuid),
}

/// A stacked series: a segment, or "Other" for the children past [`TOP_CHILDREN`].
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SeriesKey {
    Segment(Segment),
    Other,
}

struct Series {
    key: SeriesKey,
    /// The key as the JSON names it: an id, `direct` or `other`.
    name: String,
    label: String,
}

/// A month of the chart: its point as the JSON has it, and what its segments add up to.
struct Month {
    point: Map<String, Value>,
    total: i64,
}

// @parity route:GET /api/categories/{category}/monthly-breakdown
pub async fn show(Authenticated(user): Authenticated<User>, category: Category) -> laravel::Result<Response> {
    if category.user_id != user.id {
        return Err(laravel::abort(403));
    }

    let currency = user.currency_code.as_str();
    let start = laravel::now()
        .date()
        .first_of_month()
        .saturating_sub((MONTHS - 1).months());
    let tree = CategoryTree::of(user.id).await?;
    let children: HashMap<Uuid, &Category> = tree.children_of(category.id).map(|child| (child.id, child)).collect();
    let subtree: Vec<Uuid> = tree
        .ids()
        .filter(|id| tree.child_under(*id, category.id).is_some())
        .collect();

    // PHP reads the rows unordered; the primary key is the order MySQL hands them over in.
    let transactions = Transaction::query()
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & Transaction::category_id.is_in(subtree)
                & Transaction::transaction_date.ge(start)
                & Transaction::account.exists_where(Transaction::without_archived_account_activity()),
        )
        .with(Transaction::account)
        .order_by(Transaction::id)
        .get()
        .await?;
    let amounts = converted_amounts(&transactions, currency).await?;

    // Outflow categories store spending as negative amounts: flipped, the expected direction reads
    // as a positive bar, and a refund nets it down, below zero if it must.
    let orientation = if category.r#type == CategoryType::Income { 1 } else { -1 };
    let segment_of = |category_id: Option<Uuid>| {
        if children.is_empty() {
            return Segment::Leaf;
        }
        match category_id.and_then(|id| tree.child_under(id, category.id)) {
            Some(Some(child)) => Segment::Child(child),
            _ => Segment::Direct,
        }
    };

    let mut buckets: HashMap<(i16, i8), HashMap<Segment, i64>> = HashMap::new();
    let mut totals: Vec<(Segment, i64)> = Vec::new();
    for (transaction, amount) in transactions.iter().zip(amounts) {
        let amount = amount * orientation;
        let segment = segment_of(transaction.category_id);
        let date = transaction.transaction_date;
        *buckets
            .entry((date.year(), date.month()))
            .or_default()
            .entry(segment)
            .or_default() += amount;
        match totals.iter_mut().find(|(existing, _)| *existing == segment) {
            Some((_, total)) => *total += amount,
            None => totals.push((segment, amount)),
        }
    }

    let series = build_series(&category, &children, totals);
    let months = build_months(start, &buckets, &series);
    let summary = summarize(&months);

    Ok(private(
        Json(json!({
            "currency": currency,
            "category": { "id": category.id, "name": category.name },
            "series": series
                .iter()
                .map(|series| json!({ "key": series.name, "label": series.label }))
                .collect::<Vec<_>>(),
            "months": months.into_iter().map(|month| Value::Object(month.point)).collect::<Vec<_>>(),
            "summary": summary,
        }))
        .into_response(),
    ))
}

/// The segments of a parent richest first, the children capped at [`TOP_CHILDREN`] with the rest
/// as "Other", then "Direct" unless its own spending nets to zero. A leaf is one segment, named
/// after it. `totals` come in the order the rows first reached each segment.
fn build_series(
    category: &Category,
    children: &HashMap<Uuid, &Category>,
    mut totals: Vec<(Segment, i64)>,
) -> Vec<Series> {
    if children.is_empty() {
        return vec![Series {
            key: SeriesKey::Segment(Segment::Leaf),
            name: category.id.to_string(),
            label: category.name.clone(),
        }];
    }

    let direct_total: i64 = totals
        .iter()
        .filter(|(segment, _)| *segment == Segment::Direct)
        .map(|(_, total)| total)
        .sum();
    totals.retain(|(segment, _)| *segment != Segment::Direct);
    totals.sort_by_key(|(_, total)| std::cmp::Reverse(*total));

    let mut series: Vec<Series> = totals
        .iter()
        .take(TOP_CHILDREN)
        .filter_map(|(segment, _)| {
            let Segment::Child(id) = segment else {
                return None;
            };
            Some(Series {
                key: SeriesKey::Segment(*segment),
                name: id.to_string(),
                label: children.get(id)?.name.clone(),
            })
        })
        .collect();
    if totals.len() > TOP_CHILDREN {
        series.push(Series {
            key: SeriesKey::Other,
            name: "other".to_owned(),
            label: translate("Other"),
        });
    }
    if direct_total != 0 {
        series.push(Series {
            key: SeriesKey::Segment(Segment::Direct),
            name: "direct".to_owned(),
            label: translate("Direct"),
        });
    }

    series
}

/// A point a month over the whole window, gaps at zero. A segment without a series of its own
/// goes to "Other" when there is one, and drops out otherwise.
fn build_months(start: Date, buckets: &HashMap<(i16, i8), HashMap<Segment, i64>>, series: &[Series]) -> Vec<Month> {
    let columns: HashMap<SeriesKey, usize> = series
        .iter()
        .enumerate()
        .map(|(index, series)| (series.key, index))
        .collect();
    let other = columns.get(&SeriesKey::Other).copied();

    (0..MONTHS)
        .map(|offset| {
            let month = start.saturating_add(offset.months());
            let mut values: Vec<i64> = vec![0; series.len()];
            for (segment, amount) in buckets.get(&(month.year(), month.month())).into_iter().flatten() {
                if let Some(column) = columns.get(&SeriesKey::Segment(*segment)).copied().or(other) {
                    values[column] += amount;
                }
            }

            let mut point = Map::new();
            point.insert("key".to_owned(), json!(month.strftime("%Y-%m").to_string()));
            for (series, value) in series.iter().zip(&values) {
                point.insert(series.name.clone(), json!(value));
            }
            Month {
                point,
                total: values.iter().sum(),
            }
        })
        .collect()
}

/// The average a month and the trend: the later half's average against the earlier half's, `null`
/// without an earlier baseline.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "minor units fit"
)]
fn summarize(months: &[Month]) -> Value {
    let totals: Vec<i64> = months.iter().map(|month| month.total).collect();
    let half = totals.len() / 2;
    let average = |values: &[i64]| {
        if values.is_empty() {
            0.0
        } else {
            values.iter().sum::<i64>() as f64 / values.len() as f64
        }
    };
    let earlier = average(&totals[..half]);
    let recent = average(&totals[totals.len() - half..]);

    json!({
        "average_per_month": round_half_away(average(&totals)) as i64,
        "trend_percentage": (earlier != 0.0)
            .then(|| round_half_away((recent - earlier) / earlier.abs() * 100.0 * 10.0) / 10.0),
    })
}
