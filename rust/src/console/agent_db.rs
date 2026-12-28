//! `App\Console\Commands\AgentDatabaseCommand`.

use laravel::console::{Console, command, escape_markup};
use laravel::db::{self, AssertSqlSafe, Row};
use laravel::time::civil::{DateTime, Time};
use serde_json::{Map, Value};

use super::console_output;
use crate::support::json_encoding::{self, Flags};

/// Run a database query and return the result in the selected format
// The query runs as given, whatever it does: with `--prod`, the read-only grants of `PROD_DB_URL`'s
// user are what stops a write, not this command. So a refused write is the guardrail working: never
// widen those grants (`show grants for current_user` lists them), and never add a write path here.
//
// Unlike in PHP, a value that looks like a console tag (`<info>`) is printed as it is, and an error
// carries the framework's wording around MySQL's own message. The framework hides a column's
// precision and reads neither zero dates nor times outside a day: a fraction of a second shows its
// six digits, and only when it isn't zero, those dates and times fail asking for a cast, and a
// `YEAR` or `ZEROFILL` column is a number. The app's tables have no such columns.
// @parity command:agent:db
#[command("agent:db")]
pub async fn query_database(
    /// The SQL query to run
    query: String,
    /// Output format: "json" or "table"
    #[arg(long, default_value = "json")]
    format: String,
    /// Run against the production database connection
    #[arg(long)]
    prod: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let format = format.to_ascii_lowercase();
    if !matches!(format.as_str(), "json" | "table") {
        console_output::error(console, r#"Invalid format. Use "json" or "table"."#);
        return Ok(1);
    }

    let rows = match select(query, prod).await {
        Ok(rows) => rows,
        Err(error) => {
            console_output::error(console, &error.to_string());
            return Ok(1);
        }
    };

    if format == "json" {
        console.markup(escape_markup(json(rows).unwrap_or_default()));
    } else if let Some(first) = rows.first() {
        let headers: Vec<&str> = first.iter().map(|(name, _)| name.as_str()).collect();
        let cells: Vec<Vec<String>> = rows
            .iter()
            .map(|row| row.iter().map(|(_, cell)| cell.text()).collect())
            .collect();
        console_output::table(console, headers, &cells);
    } else {
        console_output::info(console, "Empty result set.");
    }

    Ok(0)
}

/// A value as PDO hands it over.
enum Cell {
    Value(Value),
    /// Bytes that aren't UTF-8, which `json_encode()` refuses.
    Binary(Vec<u8>),
}

impl Cell {
    /// `(string) $value`.
    fn text(&self) -> String {
        match self {
            Self::Value(Value::Null) => String::new(),
            Self::Value(Value::String(text)) => text.clone(),
            Self::Value(number) => match number.as_f64().filter(|_| number.is_f64()) {
                Some(float) => float_text(float),
                None => number.to_string(),
            },
            Self::Binary(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        }
    }
}

/// `(string) $float`, at PHP's default `precision` of 14 digits: in exponent form below 0.0001 and
/// from 1.0E+14 on.
fn float_text(float: f64) -> String {
    let scientific = format!("{float:.13e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or_default();
    let trimmed = |digits: &str| digits.trim_end_matches('0').trim_end_matches('.').to_owned();

    if (-4..14).contains(&exponent) {
        let decimals = usize::try_from(13 - exponent).unwrap_or_default();
        let fixed = format!("{float:.decimals$}");
        return if decimals == 0 { fixed } else { trimmed(&fixed) };
    }
    let mantissa = trimmed(mantissa);
    let fraction = if mantissa.contains('.') { "" } else { ".0" };

    format!("{mantissa}{fraction}E{exponent:+}")
}

/// A row by column name. As in a PHP object, the last of the columns sharing a name wins, in the
/// place of the first.
type Record = indexmap::IndexMap<String, Cell>;

async fn select(query: String, prod: bool) -> laravel::Result<Vec<Record>> {
    let connection = if prod {
        db::connection("prod")?
    } else {
        db::default_connection()?
    };

    connection
        .query(AssertSqlSafe(query))
        .select()
        .await?
        .iter()
        .map(|row| {
            row.column_names()
                .into_iter()
                .enumerate()
                .map(|(index, name)| Ok((name.to_owned(), cell(row, index)?)))
                .collect()
        })
        .collect()
}

/// The rows of a query as JSON objects, for the `/_test/sql` hook. Bytes that aren't UTF-8 are `null`.
#[cfg(feature = "test-hooks")]
pub async fn rows(query: String) -> laravel::Result<Vec<Value>> {
    let records = select(query, false).await?;

    Ok(records
        .into_iter()
        .map(|record| {
            let fields = record.into_iter().map(|(name, cell)| match cell {
                Cell::Value(value) => (name, value),
                Cell::Binary(_) => (name, Value::Null),
            });

            Value::Object(fields.collect())
        })
        .collect())
}

/// The column as PDO's MySQL driver types it: numbers as numbers, but a decimal, a date or an
/// integer past PHP's range as text.
fn cell(row: &Row, index: usize) -> laravel::Result<Cell> {
    if let Ok(bytes) = row.try_get::<Option<Vec<u8>>>(index) {
        return Ok(match bytes.map(String::from_utf8) {
            None => Cell::Value(Value::Null),
            Some(Ok(text)) => Cell::Value(text.into()),
            Some(Err(error)) => Cell::Binary(error.into_bytes()),
        });
    }

    let value: Value = if let Ok(integer) = row.try_get::<i64>(index) {
        integer.into()
    } else if let Ok(integer) = row.try_get::<u64>(index) {
        integer.to_string().into()
    } else if let Ok(float) = row.try_get::<f32>(index) {
        // Six significant digits, C's FLT_DIG.
        format!("{float:.5e}").parse::<f64>()?.into()
    } else if let Ok(float) = row.try_get::<f64>(index) {
        float.into()
    } else if let Ok(time) = row.try_get::<Time>(index) {
        with_fraction(time.strftime("%H:%M:%S").to_string(), time.subsec_nanosecond()).into()
    } else if let Ok(moment) = row.try_get::<DateTime>(index) {
        if is_date(row, index) {
            moment.date().to_string().into()
        } else {
            with_fraction(
                moment.strftime("%Y-%m-%d %H:%M:%S").to_string(),
                moment.subsec_nanosecond(),
            )
            .into()
        }
    } else {
        let name = row.column_names()[index].to_owned();
        return Err(laravel::Error::msg(format!(
            "Can't read the value of `{name}`: select it with cast(… as char)."
        )));
    };

    Ok(Cell::Value(value))
}

/// Whether the column is a `DATE`, which reads as a `DATETIME` at midnight. The framework names a
/// column's type only when it refuses to decode it.
fn is_date(row: &Row, index: usize) -> bool {
    row.try_get::<bool>(index)
        .is_err_and(|error| format!("{error:?}").contains("`MYSQL_TYPE_DATE`"))
}

fn with_fraction(text: String, nanoseconds: i32) -> String {
    match nanoseconds / 1_000 {
        0 => text,
        microseconds => format!("{text}.{microseconds:06}"),
    }
}

/// `json_encode()` with the command's flags, or `None` where it fails: a value isn't UTF-8.
fn json(rows: Vec<Record>) -> Option<String> {
    let rows = rows
        .into_iter()
        .map(|row| {
            let fields = row
                .into_iter()
                .map(|(name, cell)| match cell {
                    Cell::Value(value) => Some((name, value)),
                    Cell::Binary(_) => None,
                })
                .collect::<Option<Map<_, _>>>()?;

            // PHP writes an array keyed 0, 1, 2… as a list.
            Some(
                if fields
                    .keys()
                    .enumerate()
                    .all(|(index, name)| *name == index.to_string())
                {
                    Value::Array(fields.into_iter().map(|(_, value)| value).collect())
                } else {
                    Value::Object(fields)
                },
            )
        })
        .collect::<Option<Vec<_>>>()?;

    Some(json_encoding::encode_with(
        &Value::Array(rows),
        Flags {
            unescaped_slashes: true,
            unescaped_unicode: true,
            pretty_print: true,
        },
    ))
}
