//! `stats:api-usage` and `stats:mcp-usage`, the `UsageStatsCommand` report over one append-only
//! row per use (an API request, an MCP tool call): by what was used, by user and by day.

use laravel::console::{Console, command};
use laravel::db::{self, Builder, Condition, Row, col};
use laravel::time::Span;
use laravel::time::civil::{Date, DateTime};

use crate::config::accounts::Accounts;
use crate::console::console_output;
use crate::enums::ApiCredential;
use crate::locale::ucfirst;
use crate::rules::cast_to_int;
use crate::support::dates;

/// What one report is about: `UsageStatsCommand`'s abstract methods and the hooks a surface
/// overrides.
struct Surface {
    /// As printed in the headings.
    name: &'static str,
    table: &'static str,
    /// What a row is, singular: `units` adds an `s`.
    unit: &'static str,
    /// The column naming what was used, singular: `dimensions` adds an `s`.
    dimension: &'static str,
    /// How the rows are named in the "nothing to report" line, when not `units`.
    usage_name: Option<&'static str>,
    /// Rows of this credential are the app's own calls, not usage: `usageSince()`.
    own_credential: Option<ApiCredential>,
    /// The breakdowns after the one by dimension: `renderExtra()`.
    extra_breakdowns: &'static [Breakdown<'static>],
}

impl Surface {
    fn units(&self) -> String {
        format!("{}s", self.unit)
    }
}

/// One `renderShares()` table: its heading, the label of its first column and the columns it
/// groups by.
struct Breakdown<'a> {
    heading: &'a str,
    label: &'a str,
    columns: &'a [&'a str],
}

const API: Surface = Surface {
    name: "API",
    table: "api_requests",
    unit: "request",
    dimension: "endpoint",
    usage_name: None,
    own_credential: Some(ApiCredential::Dashboard),
    extra_breakdowns: &[
        Breakdown {
            heading: "By status",
            label: "Status",
            columns: &["status"],
        },
        Breakdown {
            heading: "By credential",
            label: "Credential",
            columns: &["credential", "oauth_client_id"],
        },
    ],
};

const MCP: Surface = Surface {
    name: "MCP",
    table: "mcp_tool_calls",
    unit: "call",
    dimension: "tool",
    usage_name: Some("tool calls"),
    own_credential: None,
    extra_breakdowns: &[],
};

/// Show public API usage: requests per endpoint, status, credential, user and day
// @parity command:stats:api-usage
#[command("stats:api-usage")]
pub async fn api_usage(
    /// Days of history to report on
    #[arg(long, num_args = 0..=1, default_value = "30", default_missing_value = "")]
    days: String,
    /// Users listed in the per-user table
    #[arg(long, num_args = 0..=1, default_value = "20", default_missing_value = "")]
    top: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    Report::new(&API, &days, &top).await?.render(console).await
}

/// Show MCP usage: calls per tool, calls per user and daily totals
// @parity command:stats:mcp-usage
#[command("stats:mcp-usage")]
pub async fn mcp_usage(
    /// Days of history to report on
    #[arg(long, num_args = 0..=1, default_value = "30", default_missing_value = "")]
    days: String,
    /// Users listed in the per-user table
    #[arg(long, num_args = 0..=1, default_value = "20", default_missing_value = "")]
    top: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    Report::new(&MCP, &days, &top).await?.render(console).await
}

struct Report {
    surface: &'static Surface,
    days: i64,
    top: i64,
    since: Option<Date>,
    shared_emails: Vec<String>,
}

impl Report {
    /// `--days` and `--top` as PHP's `(int)` reads them, at least 1.
    async fn new(surface: &'static Surface, days: &str, top: &str) -> laravel::Result<Self> {
        let days = cast_to_int(days).max(1);
        // Before year 0, MySQL can't compare a row with Carbon's date, so PHP finds no rows: the
        // window opens nowhere.
        let today = dates::app_date(laravel::now().timestamp());
        let since = Span::new()
            .try_days(days - 1)
            .and_then(|span| today.checked_sub(span))
            .ok()
            .filter(|since| since.year() >= 0);

        Ok(Self {
            surface,
            days,
            top: cast_to_int(top).max(1),
            since,
            shared_emails: Accounts::current().await?.shared_account_emails(),
        })
    }

    async fn render(&self, console: &mut Console) -> laravel::Result<u8> {
        let surface = self.surface;
        let total: i64 = self.usage().count().await?.try_into()?;
        let window = format!("{} {}", self.days, if self.days == 1 { "day" } else { "days" });

        if total == 0 {
            let usage_name = surface.usage_name.map_or_else(|| surface.units(), str::to_owned);
            console_output::warn(
                console,
                &format!("No {} {usage_name} in the last {window}.", surface.name),
            );
            return Ok(0);
        }

        let users = self
            .usage()
            .select([col("user_id").count_distinct().alias("users")])
            .first::<(i64,)>()
            .await?
            .map_or(0, |(users,)| users);

        console.new_line();
        console.markup(format!(
            "<options=bold>{} usage — last {window}</> (since {})",
            surface.name,
            self.since
                .map_or_else(String::new, |since| since.strftime("%Y-%m-%d").to_string())
        ));
        console.markup(format!(
            "  {}: <fg=cyan>{total}</>   Users: <fg=cyan>{users}</>",
            ucfirst(&surface.units())
        ));

        let by_dimension = Breakdown {
            heading: &format!("By {}", surface.dimension),
            label: &ucfirst(surface.dimension),
            columns: &[surface.dimension],
        };
        self.render_shares(console, &by_dimension, total).await?;
        for breakdown in surface.extra_breakdowns {
            self.render_shares(console, breakdown, total).await?;
        }
        self.render_users(console).await?;
        self.render_days(console).await?;

        Ok(0)
    }

    /// `usageSince()`: the rows since the window opened, the shared demo and press accounts left
    /// out, and for the API the widget gateway's own dashboard calls too.
    fn usage(&self) -> Builder {
        let table = self.surface.table;
        let shared_ids = db::table("users")
            .select(["id"])
            .filter(col("email").is_in(self.shared_emails.clone()));
        let opened = self.since.map_or_else(
            || Condition::from(db::raw!("0 = 1")),
            |since| col(format!("{table}.created_at")).ge(dates::utc(since.at(0, 0, 0, 0))),
        );
        let mut filter = opened & col("user_id").is_not_in(shared_ids);
        if let Some(credential) = self.surface.own_credential {
            filter &= col("credential").ne(credential);
        }

        db::table(table).filter(filter)
    }

    /// `renderShares()`: rows grouped by `columns`, most used first, each named after its non-null
    /// values joined with `:`.
    async fn render_shares(&self, console: &mut Console, breakdown: &Breakdown<'_>, total: i64) -> laravel::Result<()> {
        let columns = breakdown.columns;
        let mut selections: Vec<db::Selection> = columns.iter().map(|column| col(*column).alias(*column)).collect();
        selections.push(col("*").count().alias("calls"));
        selections.push(col("user_id").count_distinct().alias("users"));
        let rows = self
            .usage()
            .select(selections)
            .group_by(columns.iter().copied())
            .order_by(col("calls").desc())
            .into_query()
            .select()
            .await?;

        let cells: Vec<[String; 4]> = rows
            .iter()
            .map(|row| {
                let name: Vec<String> = (0..columns.len())
                    .map(|index| cell(row, index))
                    .collect::<laravel::Result<Vec<_>>>()?
                    .into_iter()
                    .flatten()
                    .collect();
                let calls: i64 = row.try_get(columns.len())?;
                #[expect(clippy::cast_precision_loss, reason = "PHP divides as floats")]
                let share = calls as f64 / total as f64 * 100.0;

                Ok([
                    name.join(":"),
                    calls.to_string(),
                    format!("{share:.1}%"),
                    row.try_get::<i64>(columns.len() + 1)?.to_string(),
                ])
            })
            .collect::<laravel::Result<_>>()?;

        console.new_line();
        console_output::bold(console, breakdown.heading);
        console_output::table(
            console,
            [breakdown.label, &ucfirst(&self.surface.units()), "%", "Users"],
            &cells,
        );

        Ok(())
    }

    /// `renderUsers()`: the heaviest users, joined rather than eager-loaded so a deleted account
    /// still shows, marked as such.
    async fn render_users(&self, console: &mut Console) -> laravel::Result<()> {
        let surface = self.surface;
        let table = surface.table;
        let rows = self
            .usage()
            .join("users", col("users.id").eq(col(format!("{table}.user_id"))))
            .select([
                col("users.email").alias("email"),
                col("users.deleted_at").alias("deleted_at"),
                col("*").count().alias("calls"),
                col(surface.dimension).count_distinct().alias("used"),
                col(format!("{table}.created_at")).max().alias("last_used"),
            ])
            .group_by(["users.id", "users.email", "users.deleted_at"])
            .order_by(col("calls").desc())
            .limit(self.top.unsigned_abs())
            .into_query()
            .select()
            .await?;

        let cells: Vec<[String; 4]> = rows
            .iter()
            .map(|row| {
                let deleted = row.try_get::<Option<DateTime>>(1)?.is_some();
                Ok([
                    format!(
                        "{}{}",
                        row.try_get::<String>(0)?,
                        if deleted { " (deleted)" } else { "" }
                    ),
                    row.try_get::<i64>(2)?.to_string(),
                    row.try_get::<i64>(3)?.to_string(),
                    row.try_get::<DateTime>(4)?.strftime("%Y-%m-%d %H:%M:%S").to_string(),
                ])
            })
            .collect::<laravel::Result<_>>()?;

        console.new_line();
        console.markup(format!("<options=bold>By user</> (top {})", self.top));
        console_output::table(
            console,
            [
                "User",
                &ucfirst(&surface.units()),
                &ucfirst(&format!("{}s", surface.dimension)),
                &format!("Last {}", surface.unit),
            ],
            &cells,
        );

        Ok(())
    }

    /// `renderDays()`: one line per day with usage, oldest first.
    async fn render_days(&self, console: &mut Console) -> laravel::Result<()> {
        let rows = self
            .usage()
            .select([
                col(format!("{}.created_at", self.surface.table)).date().alias("day"),
                col("*").count().alias("calls"),
                col("user_id").count_distinct().alias("users"),
            ])
            .group_by(["day"])
            .order_by(col("day").asc())
            .into_query()
            .select()
            .await?;

        let cells: Vec<[String; 3]> = rows
            .iter()
            .map(|row| {
                Ok([
                    row.try_get::<Date>(0)?.strftime("%Y-%m-%d").to_string(),
                    row.try_get::<i64>(1)?.to_string(),
                    row.try_get::<i64>(2)?.to_string(),
                ])
            })
            .collect::<laravel::Result<_>>()?;

        console.new_line();
        console_output::bold(console, "By day");
        console_output::table(console, ["Day", &ucfirst(&self.surface.units()), "Users"], &cells);

        Ok(())
    }
}

/// A grouped column as PHP's `(string)` prints what PDO read, `None` for NULL: text, or a number
/// such as a status.
fn cell(row: &Row, index: usize) -> laravel::Result<Option<String>> {
    match row.try_get::<Option<String>>(index) {
        Ok(text) => Ok(text),
        Err(_) => Ok(row.try_get::<Option<i64>>(index)?.map(|number| number.to_string())),
    }
}
