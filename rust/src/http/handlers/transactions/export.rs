//! `App\Http\Controllers\TransactionExportController` and `App\Services\TransactionCsvExporter`:
//! the user's transactions as a CSV download, byte for byte what PHP's `fputcsv` writes.

use laravel::http::Download;
use laravel::http::header::{self, HeaderValue};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::stream::{self, StreamExt};
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::currencies;
use crate::models::{Account, Transaction, User};
use crate::services::transaction_filters::{Checker, ListQuery, Source};

/// `TransactionCsvExporter::HEADER`: English whatever the user's language, so the file reads the
/// same in every spreadsheet and imports back.
const HEADER: [&str; 11] = [
    "Date",
    "Description",
    "Amount",
    "Currency",
    "Account",
    "Bank",
    "Category",
    "Labels",
    "Notes",
    "Creditor",
    "Debtor",
];

/// How many rows each query reads (`lazy(500)`).
const CHUNK: u64 = 500;

/// Streams the user's transactions as CSV, narrowed by the transactions page's filters and in its
/// order, or only the rows the page has loaded when `ids` names them (`ExportTransactionsRequest`).
// @parity route:POST /transactions/export
// @parity form-request:App\Http\Requests\ExportTransactionsRequest
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input: Map<String, Value> = request.parse()?;
    let mut errors = InvalidInput::new();
    let ListQuery { filters, .. } = ListQuery::check(&mut errors, &input, user.id);
    let ids = check_ids(&mut errors, input.get("ids"));
    if !errors.is_empty() {
        return Err(errors.into());
    }

    let mut matching = filters.matching().await?;
    if let Some(ids) = ids {
        matching &= Transaction::id.is_in(ids);
    }
    let pages = Transaction::query()
        .filter(matching)
        .with((
            Transaction::account.with(Account::bank),
            Transaction::category,
            Transaction::labels,
        ))
        .order_by(Transaction::transaction_date.desc())
        .order_by(Transaction::id.desc())
        .chunk(CHUNK);

    // The byte order mark is what makes Excel read the file as UTF-8.
    let header = format!("\u{FEFF}{}", csv_line(HEADER.iter().map(|cell| (*cell).to_owned())));
    let rows = pages.map(|page| page.map(|rows| rows.iter().map(row).collect::<String>()));
    let body = stream::once(async move { Ok(header) }).chain(rows);

    let filename = format!("transactions-{}.csv", laravel::now().date());
    let mut response = Download::try_stream(filename.clone(), body)
        .content_type("text/csv; charset=UTF-8")
        .into_response();
    let headers = response.headers_mut();
    // Symfony's disposition: the name unquoted, as it needs no quoting.
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::try_from(format!("attachment; filename={filename}"))?,
    );
    // The page counts rows as they arrive to show progress; a buffering proxy would hold them back.
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));

    Ok(response)
}

/// `ids`: `nullable|array|max:10000`, each `string|uuid`.
fn check_ids(errors: &mut InvalidInput, value: Option<&Value>) -> Option<Vec<Uuid>> {
    let mut check = Checker::new(errors, Source::Json);
    let items = check.array("ids", value)?;
    if items.len() > 10_000 {
        check.fail("ids", "The ids field must not have more than 10000 items.".to_owned());
    }

    Some(
        items
            .into_iter()
            .enumerate()
            .filter_map(|(index, item)| check.uuid(&format!("ids.{index}"), item))
            .collect(),
    )
}

/// `TransactionCsvExporter::row()` as one CSV line.
fn row(transaction: &Transaction) -> String {
    let account = transaction
        .account
        .try_loaded()
        .filter(|account| account.deleted_at.is_none());
    let bank = account.and_then(|account| account.bank.try_loaded().and_then(Option::as_ref));
    let category = transaction.category.try_loaded().and_then(Option::as_ref);
    let labels: Vec<&str> = transaction
        .labels
        .try_loaded()
        .map(|labels| labels.iter().map(|label| label.name.as_str()).collect())
        .unwrap_or_default();

    csv_line([
        transaction.transaction_date.to_string(),
        text(Some(&transaction.description)),
        amount(transaction.amount, &transaction.currency_code),
        transaction.currency_code.clone(),
        text(account.map(|account| account.name.as_str())),
        text(bank.map(|bank| bank.name.as_str())),
        text(category.map(|category| category.name.as_str())),
        text(Some(&labels.join(", "))),
        text(transaction.notes.as_deref()),
        text(transaction.creditor_name.as_deref()),
        text(transaction.debtor_name.as_deref()),
    ])
}

/// A plain decimal at the currency's own scale, no symbol and no grouping, as PHP's
/// `number_format(Money::toMajor(...), decimals, '.', '')` writes it.
fn amount(minor_units: i64, currency: &str) -> String {
    let decimals = u32::from(currencies::decimals_of(currency));
    let factor = 10_u64.pow(decimals);
    let sign = if minor_units < 0 { "-" } else { "" };
    let (whole, fraction) = (minor_units.unsigned_abs() / factor, minor_units.unsigned_abs() % factor);
    if decimals == 0 {
        return format!("{sign}{whole}");
    }

    format!("{sign}{whole}.{fraction:0width$}", width = decimals as usize)
}

/// A spreadsheet runs a cell starting with one of these as a formula, and descriptions come
/// straight from the bank: a leading quote keeps it text.
fn text(value: Option<&str>) -> String {
    let value = value.unwrap_or_default();
    if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        return format!("'{value}");
    }

    value.to_owned()
}

/// PHP's `fputcsv($output, $cells, escape: '')`: a cell holding the separator, a quote, a line
/// break, a tab or a space is quoted, with its quotes doubled; lines end in `\n`.
fn csv_line(cells: impl IntoIterator<Item = String>) -> String {
    let mut line = cells
        .into_iter()
        .map(|cell| {
            if cell.contains([',', '"', '\n', '\r', '\t', ' ']) {
                format!("\"{}\"", cell.replace('"', "\"\""))
            } else {
                cell
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    line.push('\n');

    line
}
