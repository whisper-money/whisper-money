//! The transactions list's filters: `IndexTransactionRequest` (reading and validating them from the
//! query string) and `Transaction::scopeApplyFilters` (the rows they match). The page, the API's
//! count and summary, and the writes that act on "all matching" rows share them.

use laravel::db::{self, Condition};
use laravel::model::Relation;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::InvalidInput;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::currencies::{self, CURRENCIES};
use crate::enums::{CashflowBlock, CategorySource, CategoryType};
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, Label, Transaction};
use crate::rules::{TransactionShare, parse_day};
use crate::services::cashflow_block;
use crate::services::period::Period;

/// The `filters.*` of `BulkReEvaluateRulesRequest`, which `ReEvaluateTransactionRulesJob` applies
/// as sent: lists are arrays, ids aren't checked against the user's rows, and a `category_source`
/// nothing validates still filters, so one no row holds matches nothing (`None`).
pub(crate) fn re_evaluation_filters(
    check: &mut Checker<'_>,
    filters: &Map<String, Value>,
    user_id: Uuid,
) -> Option<TransactionFilters> {
    let field = |name: &str| filters.get(name);
    let date_from = check.date("filters.date_from", field("date_from"));
    let date_to = check.date("filters.date_to", field("date_to"));
    check.dates_for_block(
        "filters.",
        field("cashflow_block"),
        field("date_from"),
        field("date_to"),
    );
    let category_source = match Checker::present(field("category_source")) {
        None => None,
        Some(value) => Some(serde_json::from_value::<CategorySource>(value.clone()).ok()?),
    };

    Some(TransactionFilters {
        user_id,
        date_from,
        date_to,
        cashflow_block: check.choice("filters.cashflow_block", field("cashflow_block")),
        amount_min: check.number("filters.amount_min", field("amount_min")),
        amount_max: check.number("filters.amount_max", field("amount_max")),
        category_ids: check.list("filters.category_ids", field("category_ids"), |check, field, item| {
            check.string(field, Some(item), None)
        }),
        category_types: check.list(
            "filters.category_types",
            field("category_types"),
            |check, field, item| check.choice(field, Some(item)),
        ),
        account_ids: check.list("filters.account_ids", field("account_ids"), Checker::uuid),
        label_ids: check.list("filters.label_ids", field("label_ids"), Checker::uuid),
        creditor_name: check.string("filters.creditor_name", field("creditor_name"), None),
        debtor_name: check.string("filters.debtor_name", field("debtor_name"), None),
        search: check.string("filters.search", field("search"), None),
        category_source,
    })
}

/// The query string as the request hands it over, before any rule reads it.
#[laravel::query]
#[derive(serde::Serialize)]
pub struct RawFilters {
    date_from: Option<Value>,
    date_to: Option<Value>,
    cashflow_block: Option<Value>,
    amount_min: Option<Value>,
    amount_max: Option<Value>,
    category_ids: Option<Value>,
    category_types: Option<Value>,
    account_ids: Option<Value>,
    label_ids: Option<Value>,
    creditor_name: Option<Value>,
    debtor_name: Option<Value>,
    category_source: Option<Value>,
    search: Option<Value>,
    cursor: Option<Value>,
    per_page: Option<Value>,
}

/// What the list's filters ask for, `IndexTransactionRequest::filters()`. Dates are kept as
/// written: a saved filter or a queued re-evaluation may carry a time of day, or something that
/// isn't a date at all, which then matches nothing.
#[derive(Clone, Debug, Default)]
pub struct TransactionFilters {
    pub user_id: Uuid,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
    pub amount_min: Option<f64>,
    pub amount_max: Option<f64>,
    pub category_ids: Vec<String>,
    pub category_types: Vec<CategoryType>,
    pub account_ids: Vec<Uuid>,
    pub label_ids: Vec<Uuid>,
    pub creditor_name: Option<String>,
    pub debtor_name: Option<String>,
    pub category_source: Option<CategorySource>,
    pub search: Option<String>,
    pub cashflow_block: Option<CashflowBlock>,
}

/// The validated query of the list: its filters and how many rows a page holds.
pub struct ListQuery {
    pub filters: TransactionFilters,
    pub per_page: Option<u64>,
}

// @parity form-request:App\Http\Requests\IndexTransactionRequest
impl ListQuery {
    /// Validates the query string as `IndexTransactionRequest` does: an invalid one is a `422` for
    /// a JSON request and a redirect back with the errors for a page.
    ///
    /// # Errors
    ///
    /// Fails with the invalid fields, or when the query can't be read.
    pub async fn from_request(request: &Request, user_id: Uuid) -> laravel::Result<Self> {
        let raw: RawFilters = request.query().await?;
        let Value::Object(input) = serde_json::to_value(raw)? else {
            return Err(laravel::Error::msg("the query string reads as an object"));
        };

        Self::from_input(&input, user_id)
    }

    /// [`Self::from_request`] over input already read, such as the body of the CSV export.
    ///
    /// # Errors
    ///
    /// Fails with the invalid fields.
    pub fn from_input(input: &Map<String, Value>, user_id: Uuid) -> laravel::Result<Self> {
        let mut errors = InvalidInput::new();
        let query = Self::check(&mut errors, input, user_id);
        if !errors.is_empty() {
            return Err(errors.into());
        }

        Ok(query)
    }

    /// [`Self::from_input`], adding the errors to `errors` for a caller that validates more fields.
    /// A list may be a comma-separated string, as `prepareForValidation` reads it.
    pub fn check(errors: &mut InvalidInput, input: &Map<String, Value>, user_id: Uuid) -> Self {
        let mut check = Checker::new(errors, Source::QueryString);
        let field = |name: &str| input.get(name);

        let date_from = check.date("date_from", field("date_from"));
        let date_to = check.date("date_to", field("date_to"));
        let cashflow_block = check.choice("cashflow_block", field("cashflow_block"));
        check.dates_for_block("", field("cashflow_block"), field("date_from"), field("date_to"));
        let category_source = field("category_source")
            .and_then(|value| check.string("category_source", Some(value), None))
            .and_then(|value| check.choice::<CategorySource>("category_source", Some(&Value::String(value))));

        let filters = TransactionFilters {
            user_id,
            date_from,
            date_to,
            amount_min: check.number("amount_min", field("amount_min")),
            amount_max: check.number("amount_max", field("amount_max")),
            category_ids: check.list("category_ids", field("category_ids"), |check, field, item| {
                check.string(field, Some(item), None)
            }),
            category_types: check.list("category_types", field("category_types"), |check, field, item| {
                check.choice(field, Some(item))
            }),
            account_ids: check.list("account_ids", field("account_ids"), Checker::uuid),
            label_ids: check.list("label_ids", field("label_ids"), Checker::uuid),
            creditor_name: check.string("creditor_name", field("creditor_name"), Some(255)),
            debtor_name: check.string("debtor_name", field("debtor_name"), Some(255)),
            category_source,
            search: check.string("search", field("search"), Some(200)),
            cashflow_block,
        };
        check.string("cursor", field("cursor"), None);
        let per_page = check.per_page(field("per_page"));

        Self { filters, per_page }
    }
}

/// The filters a saved filter keeps, in the order its form requests list them.
const SAVED_KEYS: [&str; 12] = [
    "date_from",
    "date_to",
    "cashflow_block",
    "amount_min",
    "amount_max",
    "category_ids",
    "category_types",
    "account_ids",
    "label_ids",
    "creditor_name",
    "debtor_name",
    "search",
];

/// The saved filters that are lists.
const LIST_KEYS: [&str; 4] = ["category_ids", "category_types", "account_ids", "label_ids"];

/// The `filters.*` rules of `StoreSavedFilterRequest` and `UpdateSavedFilterRequest`: the list's
/// own filters, nested under `filters` and sent as JSON, so a list is never a comma-separated
/// string and the ids are any text. Gives back what `validated('filters')` holds: the keys with a
/// rule, as sent: none at all when the filters hold none of them. Errors go to `errors`.
///
/// The filters themselves must already be an object or a list (`filters` is `required|array`).
pub fn validate_saved(filters: &Value, errors: &mut InvalidInput) -> serde_json::Map<String, Value> {
    let mut check = Checker::new(errors, Source::Json);
    let get = |key: &str| filters.get(key);
    let field = |key: &str| format!("filters.{key}");

    check.date(&field("date_from"), get("date_from"));
    check.date(&field("date_to"), get("date_to"));
    check.dates_for_block("filters.", get("cashflow_block"), get("date_from"), get("date_to"));
    check.choice::<CashflowBlock>(&field("cashflow_block"), get("cashflow_block"));
    check.number(&field("amount_min"), get("amount_min"));
    check.number(&field("amount_max"), get("amount_max"));
    for list in ["category_ids", "account_ids", "label_ids"] {
        check.list(&field(list), get(list), |check, field, item| {
            check.string(field, Some(item), None)
        });
    }
    check.list(&field("category_types"), get("category_types"), |check, field, item| {
        check.choice::<CategoryType>(field, Some(item))
    });
    check.string(&field("creditor_name"), get("creditor_name"), Some(255));
    check.string(&field("debtor_name"), get("debtor_name"), Some(255));
    check.string(&field("search"), get("search"), Some(200));

    // Laravel sets a list holding items through its expanded `.*` rules, which come after the
    // others: such lists go last, and an answer's keys come in the same order as PHP's.
    let expanded = |key: &str| {
        LIST_KEYS.contains(&key)
            && get(key).is_some_and(|value| match value {
                Value::Array(items) => !items.is_empty(),
                Value::Object(entries) => !entries.is_empty(),
                _ => false,
            })
    };
    let ordered = SAVED_KEYS
        .iter()
        .filter(|key| !expanded(key))
        .chain(SAVED_KEYS.iter().filter(|key| expanded(key)));

    ordered
        .filter_map(|key| Some(((*key).to_owned(), get(key)?.clone())))
        .collect()
}

impl TransactionFilters {
    /// Whether a filter the page counts as one narrows the list (`hasFilters`): the AI-only toggle
    /// aside, which no saved filter keeps.
    #[must_use]
    pub fn narrows(&self) -> bool {
        self.date_from.is_some()
            || self.date_to.is_some()
            || self.amount_min.is_some()
            || self.amount_max.is_some()
            || !self.category_ids.is_empty()
            || !self.category_types.is_empty()
            || !self.account_ids.is_empty()
            || !self.label_ids.is_empty()
            || self.creditor_name.is_some()
            || self.debtor_name.is_some()
            || self.search.is_some()
            || self.cashflow_block.is_some()
    }

    /// The filters as the page reads them back (`appliedFilters`): every key present, lists empty
    /// and texts blank when unset.
    #[must_use]
    pub fn applied(&self) -> Value {
        json!({
            "date_from": self.date_from,
            "date_to": self.date_to,
            "amount_min": self.amount_min,
            "amount_max": self.amount_max,
            "category_ids": self.category_ids,
            "category_types": self.category_types,
            "account_ids": self.account_ids,
            "label_ids": self.label_ids,
            "creditor_name": self.creditor_name.as_deref().unwrap_or_default(),
            "debtor_name": self.debtor_name.as_deref().unwrap_or_default(),
            "category_source": self.category_source,
            "search": self.search.as_deref().unwrap_or_default(),
            "cashflow_block": self.cashflow_block,
        })
    }

    /// The owner's live rows these filters match: `Transaction::query()->where('user_id', …)
    /// ->applyFilters(…)`.
    ///
    /// # Errors
    ///
    /// Fails when the categories or the budgets a filter widens to can't be read.
    pub async fn matching(&self) -> laravel::Result<Condition> {
        Ok(Transaction::user_id.eq(self.user_id) & Transaction::not_deleted() & self.condition().await?)
    }

    /// `scopeApplyFilters`: the rows these filters match, whoever owns them.
    ///
    /// # Errors
    ///
    /// Fails when the categories or the budgets a filter widens to can't be read.
    pub async fn condition(&self) -> laravel::Result<Condition> {
        let mut conditions = vec![
            date_bound(self.date_from.as_deref(), End::From),
            date_bound(self.date_to.as_deref(), End::To),
            self.amount_min.map(|amount| amount_bound(amount, End::From)),
            self.amount_max.map(|amount| amount_bound(amount, End::To)),
            (!self.account_ids.is_empty()).then(|| Transaction::account_id.is_in(self.account_ids.clone())),
            (!self.category_types.is_empty())
                .then(|| Transaction::category.exists_where(Category::r#type.is_in(self.category_types.clone()))),
            self.category_source
                .map(|source| Transaction::category_source.eq(source)),
            filled(self.creditor_name.as_deref()).map(|name| Transaction::creditor_name.like(pattern(name))),
            filled(self.debtor_name.as_deref()).map(|name| Transaction::debtor_name.like(pattern(name))),
            filled(self.search.as_deref()).map(|term| {
                let term = pattern(term);
                Transaction::description.like(term.clone())
                    | Transaction::source_description.like(term.clone())
                    | Transaction::notes.like(term.clone())
                    | Transaction::creditor_name.like(term.clone())
                    | Transaction::debtor_name.like(term)
            }),
            self.category_or_label().await?,
        ];

        if let Some(block) = self.cashflow_block {
            let (Some(from), Some(to)) = (
                self.date_from.as_deref().and_then(parse_day),
                self.date_to.as_deref().and_then(parse_day),
            ) else {
                return Err(laravel::Error::msg(
                    "The cashflow block filter needs user_id, date_from and date_to.",
                ));
            };
            conditions.push(Some(
                cashflow_block::condition(block, self.user_id, Period::new(from, to)).await?,
            ));
        }

        Ok(db::all(conditions))
    }

    /// Categories and labels are one filter: a row matches when it sits in a wanted category (or
    /// one under it) or carries a wanted label. `uncategorized` stands for rows with no category.
    async fn category_or_label(&self) -> laravel::Result<Option<Condition>> {
        if self.category_ids.is_empty() && self.label_ids.is_empty() {
            return Ok(None);
        }

        let wants_uncategorized = self.category_ids.iter().any(|id| id == "uncategorized");
        let picked: Vec<Uuid> = self.category_ids.iter().filter_map(|id| id.parse().ok()).collect();
        let wanted = if picked.is_empty() {
            Vec::new()
        } else {
            Category::expand(self.user_id, &picked).await?
        };

        Ok(Some(db::any([
            (!wanted.is_empty()).then(|| Transaction::category_id.is_in(wanted)),
            wants_uncategorized.then(|| Transaction::category_id.is_null()),
            (!self.label_ids.is_empty())
                .then(|| Transaction::labels.exists_where(Label::id.is_in(self.label_ids.clone()))),
        ])))
    }
}

/// Which end of a range a bound closes, both inclusive.
#[derive(Clone, Copy)]
enum End {
    From,
    To,
}

/// A text filter PHP's `empty()` doesn't skip: `""` and `"0"` filter nothing.
fn filled(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty() && *text != "0")
}

/// The search text as a `LIKE` pattern. Like PHP, `%` and `_` in it stay wildcards.
fn pattern(term: &str) -> String {
    format!("%{term}%")
}

/// One end of the date range (`scopeTransactionDateWithin`): cut to its day when it reads as one,
/// compared as written otherwise, where MySQL matches nothing against it.
fn date_bound(bound: Option<&str>, end: End) -> Option<Condition> {
    let bound = bound.filter(|bound| !bound.is_empty())?;
    let value: db::Value<'static> = match parse_day(bound) {
        Some(day) => day.into(),
        None => bound.to_owned().into(),
    };

    Some(match end {
        End::From => db::raw!("transactions.transaction_date >= {value}").into(),
        End::To => db::raw!("transactions.transaction_date <= {value}").into(),
    })
}

/// An amount in major units against minor units stored at each currency's own scale: one
/// comparison per scale, over the currencies sharing it, and the 2-decimal scale for a code the
/// list doesn't know.
fn amount_bound(major_units: f64, end: End) -> Condition {
    let compare = |codes: Vec<&'static str>, known: bool, decimals: u8| {
        #[allow(clippy::cast_possible_truncation, reason = "minor units fit an i64")]
        let minor = (major_units * 10_f64.powi(i32::from(decimals))).round() as i64;
        let currency = if known {
            Transaction::currency_code.is_in(codes)
        } else {
            Transaction::currency_code.is_not_in(codes)
        };
        let amount = match end {
            End::From => Transaction::amount.ge(minor),
            End::To => Transaction::amount.le(minor),
        };
        currency & amount
    };

    let mut scales: Vec<u8> = CURRENCIES.iter().map(|currency| currency.decimals).collect();
    scales.sort_unstable();
    scales.dedup();
    let known: Vec<&'static str> = CURRENCIES.iter().map(|currency| currency.code).collect();

    db::any(
        scales
            .into_iter()
            .map(|decimals| {
                let codes = CURRENCIES
                    .iter()
                    .filter(|currency| currency.decimals == decimals)
                    .map(|currency| currency.code)
                    .collect();
                compare(codes, true, decimals)
            })
            .chain([compare(known, false, currencies::DEFAULT_DECIMALS)]),
    )
}

/// Where the filters come from, which decides how a list may be written.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// The list's query string, where `prepareForValidation` reads a comma-separated string as a
    /// list.
    QueryString,
    /// A saved filter's JSON body, where a list is a JSON array or object.
    Json,
}

/// Laravel's rules over the raw input values, collecting the errors with PHP's default messages.
/// Callers name each field in full (`filters.date_from` in a saved filter).
pub(crate) struct Checker<'a> {
    errors: &'a mut InvalidInput,
    source: Source,
    /// Whether the field being checked is a list's item, which Laravel names as written.
    in_item: bool,
}

impl<'a> Checker<'a> {
    pub fn new(errors: &'a mut InvalidInput, source: Source) -> Self {
        Self {
            errors,
            source,
            in_item: false,
        }
    }

    pub fn fail(&mut self, field: &str, message: String) {
        self.errors.add(field.to_owned(), message);
    }

    /// The field as a message names it: underscores read as spaces, except in a list item's
    /// name (`filters.label_ids.0`, any field with a numeric segment), which Laravel leaves as is.
    pub fn label(&self, field: &str) -> String {
        let names_an_item = field.split('.').any(|segment| segment.parse::<usize>().is_ok());
        if self.in_item || names_an_item {
            return field.to_owned();
        }
        field.replace('_', " ")
    }

    /// `required_with:cashflow_block` on both dates, the fields named under `prefix`: a block is
    /// cut out of a range.
    pub fn dates_for_block(
        &mut self,
        prefix: &str,
        block: Option<&Value>,
        date_from: Option<&Value>,
        date_to: Option<&Value>,
    ) {
        if Self::present(block).is_none() {
            return;
        }
        let block = self.label(&format!("{prefix}cashflow_block"));
        for (name, value) in [("date_from", date_from), ("date_to", date_to)] {
            if Self::present(value).is_none() {
                let field = format!("{prefix}{name}");
                let message = format!("The {} field is required when {block} is present.", self.label(&field));
                self.fail(&field, message);
            }
        }
    }

    /// `nullable|array` with no `.*` rule of its own: the items of a list (or of an object, as PHP
    /// arrays are both), or `None` when it is missing, null or not a list.
    pub fn array<'v>(&mut self, field: &str, value: Option<&'v Value>) -> Option<Vec<&'v Value>> {
        match Self::present(value)? {
            Value::Array(items) => Some(items.iter().collect()),
            Value::Object(items) => Some(items.values().collect()),
            _ => {
                let label = self.label(field);
                self.fail(field, format!("The {label} field must be an array."));
                None
            }
        }
    }

    /// `required|string` on a list's item (named as written): whether it is a string.
    pub fn required_string(&mut self, field: &str, value: &Value) -> bool {
        if Self::present(Some(value)).is_none() || value.as_str() == Some("") {
            self.fail(field, format!("The {field} field is required."));
            return false;
        }
        if !value.is_string() {
            self.fail(field, format!("The {field} field must be a string."));
            return false;
        }

        true
    }

    pub fn present(value: Option<&Value>) -> Option<&Value> {
        value.filter(|value| !value.is_null())
    }

    /// `nullable|string|max:…`.
    pub fn string(&mut self, field: &str, value: Option<&Value>, max: Option<usize>) -> Option<String> {
        let value = Self::present(value)?;
        let Some(text) = value.as_str() else {
            self.fail(field, format!("The {} field must be a string.", self.label(field)));
            return None;
        };
        if let Some(max) = max
            && text.chars().count() > max
        {
            self.fail(
                field,
                format!(
                    "The {} field must not be greater than {max} characters.",
                    self.label(field)
                ),
            );
            return None;
        }

        Some(text.to_owned())
    }

    /// `nullable|date_format:Y-m-d`: four-digit year, two-digit month and day, a real day.
    pub fn date(&mut self, field: &str, value: Option<&Value>) -> Option<String> {
        let value = Self::present(value)?;
        let text = value.as_str().unwrap_or_default();
        let well_formed = text.len() == 10
            && text.char_indices().all(|(index, char)| match index {
                4 | 7 => char == '-',
                _ => char.is_ascii_digit(),
            })
            && text.parse::<Date>().is_ok();
        if !well_formed {
            self.fail(
                field,
                format!("The {} field must match the format Y-m-d.", self.label(field)),
            );
            return None;
        }

        Some(text.to_owned())
    }

    /// `nullable|numeric`, as PHP's `is_numeric` reads a string.
    pub fn number(&mut self, field: &str, value: Option<&Value>) -> Option<f64> {
        let value = Self::present(value)?;
        let number = match value {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => Some(text.trim())
                .filter(|text| is_numeric(text))
                .and_then(|text| text.parse::<f64>().ok()),
            _ => None,
        }
        .filter(|number| number.is_finite());
        if number.is_none() {
            self.fail(field, format!("The {} field must be a number.", self.label(field)));
        }

        number
    }

    /// The rules of a transaction's share; `None` inherits the account's.
    pub fn transaction_share(&mut self, field: &str, value: &Value) -> Option<Decimal> {
        for message in TransactionShare::ALL.into_iter().filter_map(|rule| rule.refusal(value)) {
            self.fail(field, message.replace(":attribute", &self.label(field)));
        }

        TransactionShare::read(value)
    }

    /// An enum rule (`Rule::enum`, `in:…`): one of the backing values.
    pub fn choice<T: DeserializeOwned>(&mut self, field: &str, value: Option<&Value>) -> Option<T> {
        let value = Self::present(value)?;
        let choice = value.as_str().and_then(|text| serde_json::from_value(json!(text)).ok());
        if choice.is_none() {
            self.fail(field, format!("The selected {} is invalid.", self.label(field)));
        }

        choice
    }

    pub fn uuid(&mut self, field: &str, value: &Value) -> Option<Uuid> {
        let Some(text) = value.as_str() else {
            self.fail(field, format!("The {} field must be a string.", self.label(field)));
            return None;
        };
        match crate::rules::laravel_uuid(text) {
            Some(uuid) => Some(uuid),
            None => {
                self.fail(field, format!("The {} field must be a valid UUID.", self.label(field)));
                None
            }
        }
    }

    /// `nullable|array` with a rule for each item. A comma-separated string is a list too
    /// (`prepareForValidation`), its blank parts dropped.
    pub fn list<T>(
        &mut self,
        field: &str,
        value: Option<&Value>,
        mut item: impl FnMut(&mut Self, &str, &Value) -> Option<T>,
    ) -> Vec<T> {
        let items: Vec<(String, Value)> = match Self::present(value) {
            None => return Vec::new(),
            Some(Value::String(text)) if self.source == Source::QueryString => text
                .split(',')
                .filter(|part| !part.is_empty() && *part != "0")
                .enumerate()
                .map(|(index, part)| (index.to_string(), json!(part)))
                .collect(),
            Some(Value::Array(values)) => values
                .iter()
                .enumerate()
                .map(|(index, value)| (index.to_string(), value.clone()))
                .collect(),
            Some(Value::Object(values)) => values.iter().map(|(key, value)| (key.clone(), value.clone())).collect(),
            Some(_) => {
                self.fail(field, format!("The {} field must be an array.", self.label(field)));
                return Vec::new();
            }
        };

        self.in_item = true;
        let checked = items
            .iter()
            .filter_map(|(key, value)| item(self, &format!("{field}.{key}"), value))
            .collect();
        self.in_item = false;

        checked
    }

    /// `nullable|integer|min:10|max:100`.
    fn per_page(&mut self, value: Option<&Value>) -> Option<u64> {
        let value = Self::present(value)?;
        let text = value.as_str().unwrap_or_default();
        let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
        let integer = !digits.is_empty()
            && digits.chars().all(|char| char.is_ascii_digit())
            && (digits == "0" || !digits.starts_with('0'));
        let Some(number) = text.parse::<i64>().ok().filter(|_| integer) else {
            self.fail("per_page", "The per page field must be an integer.".to_owned());
            return None;
        };
        if number < 10 {
            self.fail("per_page", "The per page field must be at least 10.".to_owned());
            return None;
        }
        if number > 100 {
            self.fail(
                "per_page",
                "The per page field must not be greater than 100.".to_owned(),
            );
            return None;
        }

        u64::try_from(number).ok()
    }
}

/// PHP's numeric strings: an optional sign, digits with an optional fraction (or a bare fraction),
/// and an optional exponent.
fn is_numeric(text: &str) -> bool {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, exponent) = unsigned
        .split_once(['e', 'E'])
        .map_or((unsigned, None), |(mantissa, exponent)| (mantissa, Some(exponent)));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.chars().all(|char| char.is_ascii_digit());
    let mantissa_ok = digits(whole) && digits(fraction) && !(whole.is_empty() && fraction.is_empty());
    let exponent_ok = exponent.is_none_or(|exponent| {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        !exponent.is_empty() && digits(exponent)
    });

    mantissa_ok && exponent_ok
}
