//! `stats:api-usage` and `stats:mcp-usage`, the `UsageStatsCommand` report over one append-only
//! row per use (an API request, an MCP tool call): by what was used, by user and by day.

use laravel::console::{Console, command};
use laravel::db::{self, Builder, Condition, Row, col};
use laravel::time::ToSpan;
use laravel::time::civil::{Date, DateTime};

use crate::config::accounts::Accounts;
use crate::console::php_output;
use crate::enums::ApiCredential;
use crate::rules::php_int_cast;
use crate::support::dates;

/// What one report is about.
struct Surface {
    /// As printed in the headings.
    name: &'static str,
    table: &'static str,
    /// What a row is, singular and plural.
    unit: &'static str,
    units: &'static str,
    /// The column naming what was used, singular and plural.
    dimension: &'static str,
    dimensions: &'static str,
    /// How the rows are named in the "nothing to report" line.
    usage_name: &'static str,
}

const API: Surface = Surface {
    name: "API",
    table: "api_requests",
    unit: "request",
    units: "requests",
    dimension: "endpoint",
    dimensions: "endpoints",
    usage_name: "requests",
};

const MCP: Surface = Surface {
    name: "MCP",
    table: "mcp_tool_calls",
    unit: "call",
    units: "calls",
    dimension: "tool",
    dimensions: "tools",
    usage_name: "tool calls",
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
    since: Date,
    shared_emails: Vec<String>,
}

impl Report {
    /// `--days` and `--top` as PHP's `(int)` reads them, at least 1.
    async fn new(surface: &'static Surface, days: &str, top: &str) -> laravel::Result<Self> {
        let days = php_int_cast(days).max(1);
        let since = dates::app_date(laravel::now().timestamp()).checked_sub((days - 1).days())?;

        Ok(Self {
            surface,
            days,
            top: php_int_cast(top).max(1),
            since,
            shared_emails: Accounts::current().await?.shared_account_emails(),
        })
    }

    async fn render(&self, console: &mut Console) -> laravel::Result<u8> {
        let surface = self.surface;
        let total: i64 = self.usage().count().await?.try_into()?;
        let window = format!("{} {}", self.days, if self.days == 1 { "day" } else { "days" });

        if total == 0 {
            php_output::warn(
                console,
                &format!("No {} {} in the last {window}.", surface.name, surface.usage_name),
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
            self.since.strftime("%Y-%m-%d")
        ));
        console.markup(format!(
            "  {}: <fg=cyan>{total}</>   Users: <fg=cyan>{users}</>",
            ucfirst(surface.units)
        ));

        self.render_shares(
            console,
            &format!("By {}", surface.dimension),
            ucfirst(surface.dimension),
            &[surface.dimension],
            total,
        )
        .await?;
        if surface.name == API.name {
            self.render_shares(console, "By status", "Status".to_owned(), &["status"], total)
                .await?;
            self.render_shares(
                console,
                "By credential",
                "Credential".to_owned(),
                &["credential", "oauth_client_id"],
                total,
            )
            .await?;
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
        let mut filter: Condition = col(format!("{table}.created_at")).ge(dates::utc(self.since.at(0, 0, 0, 0)))
            & col("user_id").is_not_in(shared_ids);
        if self.surface.name == API.name {
            filter &= col("credential").ne(ApiCredential::Dashboard);
        }

        db::table(table).filter(filter)
    }

    /// `renderShares()`: rows grouped by `columns`, most used first, each named after its non-null
    /// values joined with `:`.
    async fn render_shares(
        &self,
        console: &mut Console,
        heading: &str,
        label: String,
        columns: &[&str],
        total: i64,
    ) -> laravel::Result<()> {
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
                let name: Vec<String> = (0..columns.len()).filter_map(|index| cell(row, index)).collect();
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
        php_output::bold(console, heading);
        php_output::table(
            console,
            [label.as_str(), &ucfirst(self.surface.units), "%", "Users"],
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
                        cell(row, 0).unwrap_or_default(),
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
        php_output::table(
            console,
            [
                "User",
                &ucfirst(surface.units),
                &ucfirst(surface.dimensions),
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
        php_output::bold(console, "By day");
        php_output::table(console, ["Day", &ucfirst(self.surface.units), "Users"], &cells);

        Ok(())
    }
}

/// A grouped column as PHP's `(string)` prints what PDO read, `None` for NULL: text, or a number
/// such as a status.
fn cell(row: &Row, index: usize) -> Option<String> {
    row.try_get::<Option<String>>(index)
        .or_else(|_| {
            row.try_get::<Option<i64>>(index)
                .map(|number| number.map(|number| number.to_string()))
        })
        .ok()
        .flatten()
}

/// `Str::ucfirst()`.
fn ucfirst(text: &str) -> String {
    let mut characters = text.chars();
    characters
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().chain(characters).collect())
}
