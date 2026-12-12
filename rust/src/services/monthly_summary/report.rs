//! `ReportPresenter`: a frozen summary as the sentences and micro-charts the report screen prints,
//! and the headline the dashboard notice repeats. A row with nothing to say is dropped rather than
//! printed as zeroes, which is also what makes a first month work.

use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::{as_bool, as_float, as_int};
use crate::locale::{Translations, ucfirst};
use crate::mail::markdown::escape;
use crate::models::{MonthlySummary, figure};
use crate::support::dates::{month_and_year, month_name, short_month_and_year, short_month_name};
use crate::support::figures::{count, money_in, percent};
use crate::support::money::{php_float_string, php_json_float, php_round};

const LISTED_MONTHLY_GOALS: usize = 3;

/// The three-category bar's shades, matching the app's charts.
const SPLIT_SHADES: [&str; 3] = ["#18181b", "#52525b", "#a1a1aa"];

/// What a report is written with: the summary, the language of its sentences, and the region
/// its amounts are written in (the reader's, `User::formatLocale()`).
pub struct Report<'a> {
    summary: &'a MonthlySummary,
    language: &'a str,
    money_locale: &'a str,
    lines: Translations,
    month: Date,
    currency: String,
}

impl<'a> Report<'a> {
    #[must_use]
    pub fn new(summary: &'a MonthlySummary, language: &'a str, money_locale: &'a str) -> Self {
        Self {
            summary,
            language,
            money_locale,
            lines: Translations::of(language),
            month: summary.period_start(),
            currency: match figure(&summary.payload, "currency") {
                Value::Null => "EUR".to_owned(),
                other => text_of(other),
            },
        }
    }

    /// The report screen's `report` prop (`present`). `pro` decides whether the rule suggestions
    /// are a to-do or an upsell elsewhere.
    #[must_use]
    pub fn present(&self, pro: bool) -> Value {
        json!({
            "monthName": month_name(self.month, self.language),
            // A title, read on its own in the breadcrumb and the tab, so capitalised.
            "monthLabel": ucfirst(&month_and_year(self.month, self.language)),
            "headline": self.headline(),
            "lede": self.lede(),
            "rows": self.rows(),
            "todos": self.todos(pro),
        })
    }

    /// The month as a sentence names it (`isoFormat('MMMM')`).
    #[must_use]
    pub fn month_in_sentence(&self) -> &'static str {
        month_name(self.month, self.language)
    }

    #[must_use]
    pub fn headline(&self) -> String {
        let rate = as_float(self.figure("cashflow.savings_rate"));

        if rate <= 0.0 {
            return self.line(
                "You spent :amount more than you earned in :month.",
                &[
                    ("amount", &self.money(as_int(self.figure("cashflow.net")).abs())),
                    ("month", self.month_in_sentence()),
                ],
            );
        }

        self.line(
            "You saved :rate of what you earned in :month.",
            &[
                ("rate", &percent(rate, self.language, false, 1)),
                ("month", self.month_in_sentence()),
            ],
        )
    }

    fn lede(&self) -> String {
        if !as_bool(self.figure("has_history")) {
            return self.lines.get(
                "Your first month with us closed. From next month on this email also compares it against the one before.",
            );
        }

        let streak = as_int(self.figure("streak_months"));
        if streak < 2 {
            return self
                .lines
                .get("Here is the month, and three things you can close in five minutes.");
        }

        let key = if as_bool(self.figure("best_savings_rate_in_year")) {
            ":count months in a row in the black, and the best of them."
        } else {
            ":count months in a row in the black."
        };

        self.line(key, &[("count", &count(streak, self.language))])
    }

    fn rows(&self) -> Vec<Value> {
        [
            self.net_worth_row(),
            self.savings_row(),
            self.categories_row(),
            self.drop_row(),
            self.invested_row(),
            self.budgets_row(),
            self.monthly_goals_row(),
            self.goal_row(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn net_worth_row(&self) -> Option<Value> {
        let current = as_int(self.figure("net_worth.current"));
        if current == 0 {
            return None;
        }

        let diff = as_int(self.figure("net_worth.diff"));
        let history = self.figure("net_worth.history").as_array().cloned().unwrap_or_default();
        let text = if as_bool(self.figure("has_history")) && diff != 0 {
            let direction = self.lines.get(if diff > 0 { "more" } else { "less" });
            self.line(
                "Your net worth is :amount, :diff :direction than when :month closed.",
                &[
                    ("amount", &strong(&self.money(current))),
                    ("diff", &strong(&self.money(diff.abs()))),
                    ("direction", &direction),
                    ("month", month_name(self.previous_month(), self.language)),
                ],
            )
        } else {
            self.line(
                "Your net worth is :amount.",
                &[("amount", &strong(&self.money(current)))],
            )
        };
        let first = history.first().and_then(|point| point["month"].as_str());

        Some(json!({
            "text": text,
            "viz": "sparkline",
            "data": {
                "points": normalise(&history.iter().map(|point| as_int(&point["value"])).collect::<Vec<_>>()),
                "left": self.short_month(first),
                "right": self.short_month(Some(&self.summary.period)),
            },
        }))
    }

    fn savings_row(&self) -> Option<Value> {
        let income = as_int(self.figure("cashflow.income"));
        let net = as_int(self.figure("cashflow.net"));
        if income <= 0 || net <= 0 {
            return None;
        }
        let rate = as_float(self.figure("cashflow.savings_rate"));

        Some(json!({
            "text": self.line(
                "That saving is :saved of the :income that came in.",
                &[("saved", &strong(&self.money(net))), ("income", &strong(&self.money(income)))],
            ),
            "viz": "bar",
            "data": {
                "segments": [{ "width": php_json_float(rate), "colour": "#059669" }],
                "left": self.lines.get("Saved"),
                "right": percent(rate, self.language, false, 1),
            },
        }))
    }

    fn categories_row(&self) -> Option<Value> {
        let top = self.figure("categories.top").as_array().cloned().unwrap_or_default();
        let total = as_int(self.figure("categories.total"));
        if top.len() < 3 || total <= 0 {
            return None;
        }
        let names: Vec<String> = top.iter().map(|category| escape(&text_of(&category["name"]))).collect();

        Some(json!({
            "text": self.line(
                "Three categories took :top of the :total you spent: :names.",
                &[
                    ("top", &strong(&self.money(top.iter().map(|category| as_int(&category["amount"])).sum()))),
                    ("total", &strong(&self.money(total))),
                    ("names", &self.list(names)),
                ],
            ),
            "viz": "bar",
            "data": {
                "segments": top
                    .iter()
                    .zip(SPLIT_SHADES)
                    .map(|(category, colour)| json!({ "width": php_json_float(as_float(&category["share"])), "colour": colour }))
                    .collect::<Vec<_>>(),
                "left": self.lines.get("Those three"),
                "right": percent(as_float(self.figure("categories.top_share")), self.language, false, 1),
            },
        }))
    }

    fn drop_row(&self) -> Option<Value> {
        let drop = self.figure("biggest_drop");
        if drop.is_null() || !as_bool(self.figure("has_history")) {
            return None;
        }
        let before = as_int(&drop["previous_amount"]);
        let now = as_int(&drop["amount"]);
        let previous = self.previous_month();
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            reason = "amounts fit an f64"
        )]
        let height = if before > 0 {
            php_round(now as f64 / before as f64 * 100.0) as i64
        } else {
            0
        };

        Some(json!({
            "text": self.line(
                "You spent :percent less on :name than in :month: :now against :before.",
                &[
                    ("percent", &strong(&percent(as_float(&drop["change_percent"]).abs(), self.language, false, 1))),
                    ("name", &escape(&text_of(&drop["name"]).to_lowercase())),
                    ("month", month_name(previous, self.language)),
                    ("now", &strong(&self.money(now))),
                    ("before", &strong(&self.money(before))),
                ],
            ),
            "viz": "columns",
            "data": {
                "columns": [
                    { "height": 100, "colour": "#e4e4e7", "label": short_month_name(previous, self.language) },
                    { "height": height, "colour": "#059669", "label": short_month_name(self.month, self.language) },
                ],
            },
        }))
    }

    fn invested_row(&self) -> Option<Value> {
        let invested = self.figure("invested");
        let gain = as_int(&invested["gain"]);
        if invested.is_null() || gain == 0 {
            return None;
        }
        let value = as_int(&invested["value"]);
        #[allow(clippy::cast_precision_loss, reason = "amounts fit an f64")]
        let share = |amount: i64| amount as f64 / value.max(1) as f64 * 100.0;
        let text = if gain > 0 {
            self.line(
                "Your investment accounts hold :gain in gains over what you put in.",
                &[("gain", &strong(&self.money(gain)))],
            )
        } else {
            self.line(
                "Your investment accounts are :gain below what you put in.",
                &[("gain", &strong(&self.money(gain.abs())))],
            )
        };

        Some(json!({
            "text": text,
            "viz": "bar",
            "data": {
                "segments": [
                    { "width": bar_width(share(as_int(&invested["contributed"]))), "colour": "#d4d4d8" },
                    { "width": bar_width(share(gain)), "colour": if gain > 0 { "#059669" } else { "#dc2626" } },
                ],
                "left": self.lines.get("Paid in"),
                "right": self.money(value),
            },
        }))
    }

    fn budgets_row(&self) -> Option<Value> {
        let total = as_int(self.figure("budgets.total"));
        if total == 0 {
            return None;
        }
        let met = as_int(self.figure("budgets.met"));
        let overspent = self.figure("budgets.overspent").as_array().cloned().unwrap_or_default();
        let text = if overspent.is_empty() {
            self.line(
                "You met all :total of your budgets.",
                &[("total", &strong(&count(total, self.language)))],
            )
        } else {
            let names = overspent
                .iter()
                .map(|budget| {
                    format!(
                        "{} ({})",
                        escape(&text_of(&budget["name"])),
                        strong(&self.signed_money(as_int(&budget["over_by"])))
                    )
                })
                .collect();
            self.line(
                "You met :met of :total budgets. You went over on :names.",
                &[
                    ("met", &strong(&count(met, self.language))),
                    ("total", &strong(&count(total, self.language))),
                    ("names", &self.list(names)),
                ],
            )
        };
        let over = self.line(":count over", &[("count", &count(total - met, self.language))]);

        Some(self.dots(text, met, total - met, over))
    }

    /// Each monthly goal against that month's own target.
    fn monthly_goals_row(&self) -> Option<Value> {
        let section = self.figure("monthly_goals");
        if section.is_null() {
            return None;
        }
        let total = as_int(&section["total"]);
        let met = as_int(&section["met"]);
        let missed = total - met;
        let text = self.line(
            "You met :met of :total monthly savings goals: :goals.",
            &[
                ("met", &strong(&count(met, self.language))),
                ("total", &strong(&count(total, self.language))),
                (
                    "goals",
                    &self.monthly_goals_list(section["goals"].as_array().cloned().unwrap_or_default()),
                ),
            ],
        );
        let right = self.line(":count missed", &[("count", &count(missed, self.language))]);

        Some(self.dots(text, met, missed, right))
    }

    /// The goals furthest below their target first, three at most.
    fn monthly_goals_list(&self, mut goals: Vec<Value>) -> String {
        goals.sort_by_key(|goal| as_int(&goal["difference"]));
        let mut items: Vec<String> = goals
            .iter()
            .take(LISTED_MONTHLY_GOALS)
            .map(|goal| {
                format!(
                    "{} ({})",
                    escape(&text_of(&goal["name"])),
                    strong(&self.signed_money(as_int(&goal["difference"])))
                )
            })
            .collect();
        if goals.len() > LISTED_MONTHLY_GOALS {
            #[allow(clippy::cast_possible_wrap, reason = "a handful of goals")]
            let more = (goals.len() - LISTED_MONTHLY_GOALS) as i64;
            items.push(escape(
                &self.line(":count more", &[("count", &count(more, self.language))]),
            ));
        }

        self.list(items)
    }

    /// A row of dots, one per item, the met ones filled.
    fn dots(&self, text: String, met: i64, over: i64, right: String) -> Value {
        json!({
            "text": text,
            "viz": "dots",
            "data": {
                "met": met,
                "over": over,
                "left": self.line(":count met", &[("count", &count(met, self.language))]),
                "right": right,
            },
        })
    }

    fn goal_row(&self) -> Option<Value> {
        let goal = self.figure("goal");
        if goal.is_null() {
            return None;
        }
        let name = text_of(&goal["name"]);
        let progress = as_float(&goal["percent"]);
        let written = percent(progress, self.language, false, 1);

        Some(json!({
            "text": self.line(
                ":name is at :percent: :saved of the :target you set.",
                &[
                    ("name", &strong(&name)),
                    ("percent", &strong(&written)),
                    ("saved", &self.money(as_int(&goal["saved"]))),
                    ("target", &self.money(as_int(&goal["target"]))),
                ],
            ),
            "viz": "bar",
            "data": {
                "segments": [{ "width": php_json_float(progress.min(100.0)), "colour": "#18181b" }],
                "left": name,
                "right": written,
            },
        }))
    }

    /// The few things worth five minutes, each with what not doing it costs (`todos`).
    fn todos(&self, pro: bool) -> Vec<Value> {
        let mut todos = Vec::new();
        let uncategorised = as_int(self.figure("todos.uncategorised.count"));
        if uncategorised > 0 {
            todos.push(json!({
                "icon": "tag",
                "text": self.line(
                    ":count transactions in :month have no category, :amount in total. Until you sort them, the figures above are short.",
                    &[
                        ("count", &strong(&count(uncategorised, self.language))),
                        ("month", self.month_in_sentence()),
                        ("amount", &self.money(as_int(self.figure("todos.uncategorised.amount")))),
                    ],
                ),
                "action": self.lines.get("Sort them out"),
                "route": "transactions.index",
            }));
        }

        // Applying rule suggestions is a Pro feature: on a free reader the count argues the
        // upsell instead.
        let suggestions = as_int(self.figure("todos.rule_suggestions.count"));
        if pro && suggestions > 0 {
            todos.push(json!({
                "icon": "sparkle",
                "text": self.line(
                    ":count suggested rules are waiting. Applying them categorises :transactions of your transactions on their own.",
                    &[
                        ("count", &strong(&count(suggestions, self.language))),
                        ("transactions", &strong(&count(as_int(self.figure("todos.rule_suggestions.transactions")), self.language))),
                    ],
                ),
                "action": self.lines.get("See the rules"),
                "route": "automation-rules.index",
            }));
        }

        for connection in self
            .figure("todos.expiring_connections")
            .as_array()
            .into_iter()
            .flatten()
        {
            todos.push(json!({
                "icon": "alert",
                "text": self.line(
                    "Your access to :bank expires in :days days. If it lapses, next month starts with no transactions.",
                    &[
                        ("bank", &strong(&text_of(&connection["bank"]))),
                        ("days", &strong(&count(as_int(&connection["days"]), self.language))),
                    ],
                ),
                "action": self.lines.get("Renew the access"),
                "route": "settings.connections.index",
            }));
        }

        todos
    }

    fn figure(&self, path: &str) -> &Value {
        figure(&self.summary.payload, path)
    }

    fn line(&self, key: &str, replace: &[(&str, &str)]) -> String {
        self.lines.line_with(key, replace)
    }

    fn previous_month(&self) -> Date {
        self.month.saturating_sub(1.month())
    }

    fn money(&self, amount: i64) -> String {
        money_in(amount, &self.currency, self.money_locale, None)
    }

    fn signed_money(&self, amount: i64) -> String {
        format!("{}{}", if amount >= 0 { "+" } else { "" }, self.money(amount))
    }

    /// `a, b and c`, over items that are already markup; empty ones (and `"0"`) dropped, as
    /// `array_filter` drops them.
    fn list(&self, items: Vec<String>) -> String {
        let mut items: Vec<String> = items
            .into_iter()
            .filter(|item| !item.is_empty() && item != "0")
            .collect();
        if items.len() < 2 {
            return items.pop().unwrap_or_default();
        }
        let last = items.pop().unwrap_or_default();

        format!("{} {} {last}", items.join(", "), self.lines.get("and"))
    }

    fn short_month(&self, period: Option<&str>) -> String {
        period
            .and_then(|period| format!("{period}-01").parse::<Date>().ok())
            .map(|month| short_month_and_year(month, self.language))
            .unwrap_or_default()
    }
}

/// Emphasis applied here, so a translator never carries markup through.
pub(super) fn strong(value: &str) -> String {
    format!("<strong>{}</strong>", escape(value))
}

/// `(string) $value`, as PHP casts a scalar out of the payload.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        Value::Bool(true) => "1".to_owned(),
        Value::Bool(false) => String::new(),
        Value::Number(number) if number.is_f64() => php_float_string(number.as_f64().unwrap_or_default()),
        other => other.to_string(),
    }
}

/// A series as 0-100 heights: the sparkline shows the shape, the sentence carries the numbers.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "amounts fit an f64"
)]
fn normalise(values: &[i64]) -> Vec<i64> {
    if values.len() < 2 {
        return vec![50, 50];
    }
    let low = values.iter().copied().min().unwrap_or(0);
    let span = (values.iter().copied().max().unwrap_or(0) - low).max(1);

    values
        .iter()
        .map(|value| php_round((value - low) as f64 / span as f64 * 100.0) as i64)
        .collect()
}

/// A segment width, clamped: a ratio against a near-zero denominator is not a width.
#[allow(clippy::cast_possible_truncation, reason = "clamped to 0..=100")]
fn bar_width(percent: f64) -> i64 {
    (php_round(percent) as i64).clamp(0, 100)
}
