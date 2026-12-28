//! `EmailPresenter`: what the monthly email says about a frozen summary. A headline, up to three
//! tiles and a line about what waits in the report, in percentages and counts only: an email sits in
//! an inbox for years, so every amount stays in the app.

use super::report::Report;
use super::{as_bool, as_float, as_int, as_text};
use crate::locale::Translations;
use crate::models::{Achievement, MonthlySummary, User};
use crate::services::achievements::catalog;
use crate::support::dates::{add_months_overflowing, month_name};
use crate::support::figures::{count, percent};
use crate::support::money::round_half_away_to;
use laravel::time::civil::Date;
use laravel::time::tz::TimeZone;

/// A strip, not a table: the headline already carries the savings rate.
const MAX_TILES: usize = 3;

/// One tile of the strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub value: String,
    pub label: String,
    pub sub: String,
    /// Whether the change is good or bad news, for one worth colouring.
    pub tone: Option<Tone>,
}

/// Which way a change reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
}

impl Tone {
    /// The tile's colour (`mail.summary.kpis`).
    #[must_use]
    pub const fn colour(tone: Option<Self>) -> &'static str {
        match tone {
            Some(Self::Good) => "#059669",
            Some(Self::Bad) => "#dc2626",
            None => "#18181b",
        }
    }
}

/// `EmailPresenter::present()`.
#[derive(Clone, Debug)]
pub struct Presented {
    /// `MonthlySummaryEmail::dripSubject()`.
    pub subject: String,
    pub month_name: &'static str,
    pub headline: String,
    pub lede: String,
    pub kpis: Vec<Tile>,
    pub analysis_teaser: String,
    pub inside: String,
    /// Said when the month went out before every source checked in
    /// (`MonthlySummaryEmail::incompleteNotice()`).
    pub incomplete_notice: String,
}

/// The email's figures for `summary`, written in `language`.
///
/// # Errors
///
/// Fails when the reader's medals can't be read.
pub async fn present(user: &User, summary: &MonthlySummary, language: &str, pro: bool) -> laravel::Result<Presented> {
    let medals = earned_count(user, summary).await?;
    let money_locale = user.formatting_locale();
    let report = Report::new(summary, language, &money_locale);
    let copy = Copy {
        summary,
        language,
        lines: Translations::of(language),
        month_name: month_name(summary.period_start(), language),
    };

    Ok(Presented {
        subject: copy.subject(),
        month_name: copy.month_name,
        headline: copy.headline(),
        lede: report.lede(),
        kpis: copy.kpis(),
        analysis_teaser: copy.analysis_teaser(),
        inside: copy.inside(medals, i64::try_from(report.todos(pro).len()).unwrap_or(i64::MAX)),
        incomplete_notice: copy.incomplete_notice(),
    })
}

/// The medals the reported month earned (`AchievementsSection::earnedCount`).
async fn earned_count(user: &User, summary: &MonthlySummary) -> laravel::Result<i64> {
    let month = summary.period_start();
    let earned: Vec<Achievement> = user.achievements().get().await?;

    Ok(earned
        .iter()
        .filter(|achievement| achievement.achieved_on == month && catalog::find(&achievement.key).is_some())
        .count()
        .try_into()
        .unwrap_or(i64::MAX))
}

/// What the email says, written for one summary in one language.
struct Copy<'a> {
    summary: &'a MonthlySummary,
    language: &'a str,
    lines: Translations,
    month_name: &'static str,
}

impl Copy<'_> {
    fn rate(&self) -> f64 {
        as_float(self.summary.figure("cashflow.savings_rate"))
    }

    fn percent(&self, value: f64, signed: bool) -> String {
        percent(value, self.language, signed, 1)
    }

    fn subject(&self) -> String {
        let rate = self.rate();
        let month = ("month", self.month_name);

        if rate <= 0.0 {
            return self.lines.line_with("Your :month summary", &[month]);
        }

        self.lines.line_with(
            "You saved :rate in :month",
            &[("rate", &self.percent(rate, false)), month],
        )
    }

    /// The day the figures were worked out, so a low one has an explanation attached.
    fn incomplete_notice(&self) -> String {
        let worked_out = self
            .summary
            .created_at
            .map(|at| at.to_zoned_datetime(TimeZone::UTC).date())
            .map(|day| format!("{} {}", day.day(), self.month_name_of(day)))
            .unwrap_or_default();

        self.lines.line_with(
            "Worked out on :date. If you have imported or synced anything since, the app has the fuller picture.",
            &[("date", &worked_out)],
        )
    }

    fn month_name_of(&self, day: Date) -> &'static str {
        month_name(day, self.language)
    }

    /// Written here rather than borrowed from the report: the report names a shortfall in money,
    /// the email says it as a share of what came in.
    fn headline(&self) -> String {
        let rate = self.rate();
        let month = ("month", self.month_name);

        if rate > 0.0 {
            return self.lines.line_with(
                "You saved :rate of what you earned in :month.",
                &[("rate", &self.percent(rate, false)), month],
            );
        }

        // Zero is a month with no income to measure against, or one that broke exactly even.
        if rate == 0.0 {
            return self.lines.line_with("This is how your :month went.", &[month]);
        }

        self.lines.line_with(
            "You spent :rate more than you earned in :month.",
            &[("rate", &self.percent(rate.abs(), false)), month],
        )
    }

    fn kpis(&self) -> Vec<Tile> {
        [
            self.net_worth_tile(),
            self.spending_tile(),
            self.met_tile("budgets", "Budgets"),
            self.goal_tile(),
            // Last, so it only takes a slot the others leave free.
            self.met_tile("monthly_goals", "Monthly savings goals"),
        ]
        .into_iter()
        .flatten()
        .take(MAX_TILES)
        .collect()
    }

    /// Only against a positive base: the change is divided by the absolute previous value, so from
    /// a negative net worth its sign would mislead.
    fn net_worth_tile(&self) -> Option<Tile> {
        if !self.has_history() || as_int(self.summary.figure("net_worth.previous")) <= 0 {
            return None;
        }
        let change = as_float(self.summary.figure("net_worth.diff_percent"));

        Some(self.change_tile(change, "Net worth", tone(change)))
    }

    fn spending_tile(&self) -> Option<Tile> {
        if !self.has_history() || as_int(self.summary.figure("cashflow.previous.expense")) <= 0 {
            return None;
        }
        let change = as_float(self.summary.figure("cashflow.expense_change_percent"));

        // Spending less is the good news, so the colours run the other way.
        Some(self.change_tile(change, "Spending", tone(-change)))
    }

    /// How many of a section's items were met, out of how many: counts only.
    fn met_tile(&self, section: &str, label: &str) -> Option<Tile> {
        let total = as_int(self.summary.figure(&format!("{section}.total")));
        if total <= 0 {
            return None;
        }
        let met = as_int(self.summary.figure(&format!("{section}.met")));

        Some(Tile {
            value: self.lines.line_with(
                ":met of :total",
                &[
                    ("met", &count(met, self.language)),
                    ("total", &count(total, self.language)),
                ],
            ),
            label: self.lines.get(label),
            sub: self.lines.get("met"),
            tone: None,
        })
    }

    fn goal_tile(&self) -> Option<Tile> {
        let goal = self.summary.figure("goal");
        if goal.is_null() {
            return None;
        }

        Some(Tile {
            value: self.percent(as_float(&goal["percent"]), false),
            label: as_text(&goal["name"]),
            sub: self.lines.get("of the goal"),
            tone: None,
        })
    }

    fn change_tile(&self, change: f64, label: &str, tone: Option<Tone>) -> Tile {
        let previous = month_name(add_months_overflowing(self.summary.period_start(), -1), self.language);

        Tile {
            value: self.percent(change, shown(change) != 0.0),
            label: self.lines.get(label),
            sub: self.lines.line_with("vs :month", &[("month", previous)]),
            tone,
        }
    }

    fn has_history(&self) -> bool {
        as_bool(self.summary.figure("has_history"))
    }

    /// What the analysis is about, without a word of it: it quotes amounts, so it stays in the
    /// report. It never promises the goal projection, which the model only writes in some months.
    fn analysis_teaser(&self) -> String {
        let rate = self.rate();
        let month = ("month", self.month_name);

        if rate > 0.0 {
            return self.lines.line_with(
                "Your :month analysis, written by AI, is waiting in the report: what moved that :rate and what is going to repeat next month.",
                &[month, ("rate", &self.percent(rate, false))],
            );
        }

        let key = if rate < 0.0 {
            "Your :month analysis, written by AI, is waiting in the report: what made you spend more than you earned and what is going to repeat next month."
        } else {
            "Your :month analysis, written by AI, is waiting in the report: what shaped the month and what is going to repeat next month."
        };

        self.lines.line_with(key, &[month])
    }

    /// The line under the main button, built from what the report really holds this month so it
    /// never promises an empty section.
    fn inside(&self, medals: i64, todos: i64) -> String {
        let mut items = vec![self.lines.get("every figure in detail")];
        if medals > 0 {
            items.push(self.lines.choice(
                ":count new medal|:count new medals",
                medals,
                &[("count", &count(medals, self.language))],
            ));
        }
        if todos > 0 {
            items.push(self.lines.choice(
                "one thing to close :month|:count things to close :month",
                todos,
                &[("count", &count(todos, self.language)), ("month", self.month_name)],
            ));
        }

        self.lines.line_with(
            "Inside: :items.",
            &[("items", &join(&items, &format!(" {} ", self.lines.get("and"))))],
        )
    }
}

/// Judged on the figure as printed, so a change too small to show as anything but 0.0% is
/// neither signed nor coloured.
fn tone(goodness: f64) -> Option<Tone> {
    let shown = shown(goodness);

    if shown > 0.0 {
        Some(Tone::Good)
    } else if shown < 0.0 {
        Some(Tone::Bad)
    } else {
        None
    }
}

fn shown(percent: f64) -> f64 {
    round_half_away_to(percent, 1)
}

/// `Arr::join($items, ', ', $final)`.
fn join(items: &[String], last_glue: &str) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [head @ .., last] => format!("{}{last_glue}{last}", head.join(", ")),
    }
}
