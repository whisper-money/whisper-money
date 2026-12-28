//! `App\Services\Achievements\Progress`, `Standing`, `Presenter` and `Rarity`: the progress screen,
//! where a reader stands on the tracks a page can read cheaply, and how a medal is drawn.
//!
//! Every medal is sent, earned or not. A locked one is a silhouette: no name, pictogram or figure.
//! The exception is the next rung of each track, which arrives named, with the figure to reach and,
//! where [`standing`] can read it, how far along the reader already is.

use std::collections::HashMap;

use laravel::cache;
use laravel::db::{self, FromRow, col};
use laravel::numeric::Decimal;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use super::catalog::{self, Definition, Figure, TRACKS};
use super::history::{self, Counts};
use crate::config::achievements::Achievements;
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::{Achievement, User};
use crate::services::monthly_summary::as_float;
use crate::support::dates;
use crate::support::figures::{count, money_in, percent};
use crate::support::money::{json_float, round_half_away_to};

const SHARES_CACHE_KEY: &str = "achievements:shares";

/// The last monthly report that went out: its `Y-m` and frozen payload.
#[derive(FromRow)]
pub struct Report {
    period: String,
    payload: Value,
}

impl Report {
    /// A summary already in hand, read as the report the standing counts from.
    #[must_use]
    pub fn of(period: &str, payload: &Value) -> Self {
        Self {
            period: period.to_owned(),
            payload: payload.clone(),
        }
    }

    /// `figure('streak_months')`: the live saving streak the report froze.
    fn streak_months(&self) -> i64 {
        let figure = &self.payload["streak_months"];

        figure
            .as_i64()
            .or_else(|| figure.as_f64().map(|months| months as i64))
            .or_else(|| figure.as_str().and_then(|months| months.parse().ok()))
            .unwrap_or(0)
    }

    fn period_start(&self) -> Option<Date> {
        Date::strptime("%Y-%m-%d", format!("{}-01", self.period)).ok()
    }
}

/// The last report sent to the user (`Progress::lastReport`).
///
/// # Errors
///
/// Fails when the reports can't be read.
pub async fn last_report(user: &User) -> laravel::Result<Option<Report>> {
    db::table("monthly_summaries")
        .filter(col("user_id").eq(user.id) & col("sent_at").is_not_null())
        .select(["period", "payload"])
        .order_by(col("period").desc())
        .first()
        .await
}

/// The progress screen's props (`Progress::for`).
///
/// # Errors
///
/// Fails when the medals, transactions or reports can't be read.
pub async fn for_user(user: &User) -> laravel::Result<Value> {
    let earned: Vec<Achievement> = user.achievements().get().await?;
    let currency = catalog::currency_for(&user.currency_code);
    let shares = shares().await?;
    let report = last_report(user).await?;
    let standing = standing(user, report.as_ref()).await?;
    let lines = Translations::of(&current_language());

    Ok(json!({
        "currency": currency,
        "overview": overview(&earned, report.as_ref(), &lines),
        "tracks": tracks(&earned, currency, &shares, &standing, &lines).await?,
    }))
}

fn overview(earned: &[Achievement], report: Option<&Report>, lines: &Translations) -> Value {
    // Laravel's `sortByDesc` is stable, so the first of the latest day wins.
    let latest = earned.iter().rev().max_by_key(|achievement| achievement.achieved_on);

    json!({
        "unlocked": earned.len(),
        "total": catalog::ALL.len(),
        "streak": active_streak(report),
        "latest": latest.map(|achievement| json!({
            "name": catalog::find(&achievement.key).map(|definition| lines.get(definition.name)),
            "achieved_on": achievement.achieved_on.to_string(),
        })),
    })
}

/// The saving streak as it stands, read off the last report (`activeStreak`).
fn active_streak(report: Option<&Report>) -> Value {
    let Some(report) = report else {
        return Value::Null;
    };
    let months = report.streak_months();
    let Some(start) = report.period_start().filter(|_| months >= 1) else {
        return Value::Null;
    };

    json!({
        "months": months,
        "since": start.saturating_sub((months - 1).months()).to_string(),
    })
}

async fn tracks(
    earned: &[Achievement],
    currency: &str,
    shares: &HashMap<String, f64>,
    standing: &HashMap<&str, i64>,
    lines: &Translations,
) -> laravel::Result<Vec<Value>> {
    let earned_by_key: HashMap<&str, &Achievement> = earned
        .iter()
        .map(|achievement| (achievement.key.as_str(), achievement))
        .collect();
    let next = catalog::next(&earned_by_key.keys().map(|key| (*key).to_owned()).collect());
    let mut tracks = Vec::new();

    for (track, label) in TRACKS {
        let next_key = next.get(track).map(|definition| definition.key);
        let medals: Vec<Value> = catalog::of_track(track)
            .map(|definition| {
                medal(
                    definition,
                    earned_by_key.get(definition.key).copied(),
                    next_key == Some(definition.key),
                    currency,
                    shares,
                    standing,
                    lines,
                )
            })
            .collect();

        tracks.push(json!({
            "key": track,
            "label": lines.get(label),
            "note": note(track, lines).await?,
            "unlocked": catalog::of_track(track).filter(|definition| earned_by_key.contains_key(definition.key)).count(),
            "medals": medals,
        }));
    }

    Ok(tracks)
}

fn medal(
    definition: &Definition,
    earned: Option<&Achievement>,
    next: bool,
    currency: &str,
    shares: &HashMap<String, f64>,
    standing: &HashMap<&str, i64>,
    lines: &Translations,
) -> Value {
    let shown = earned.is_some() || next;
    let figure = if shown { milestone(definition, currency) } else { None };
    let state = match (earned, next) {
        (Some(_), _) => "earned",
        (None, true) => "next",
        (None, false) => "locked",
    };

    json!({
        "key": definition.key,
        "rarity": definition.rarity.as_str(),
        "share": shares.get(definition.key).map(|share| json_float(*share)),
        "state": state,
        "name": shown.then(|| lines.get(definition.name)),
        "icon": shown.then_some(definition.icon),
        "figure": figure,
        "reached": earned.and_then(reached),
        "achieved_on": earned.map(|achievement| achievement.achieved_on.to_string()),
        "progress": if next { progress(figure.as_ref(), standing.get(definition.track).copied()) } else { None },
    })
}

/// The one thing a track has to explain about itself: where streaks start counting.
async fn note(track: &str, lines: &Translations) -> laravel::Result<Option<String>> {
    if track != "streaks" {
        return Ok(None);
    }

    let from = Achievements::current().await?.streaks_from;
    let month = Date::strptime("%Y-%m-%d", format!("{from}-01"))?;

    Ok(Some(
        lines
            .get("Counting from :month on, when achievements arrived.")
            .replace(":month", &dates::month_and_year(month, &current_language())),
    ))
}

/// The milestone a medal stands for: the rung of its ladder, the rate, the count; `None` for an
/// event (`Presenter::milestone`).
#[must_use]
pub fn milestone(definition: &Definition, currency: &str) -> Option<Value> {
    if let Some(ladder) = definition.ladder() {
        let rung = catalog::rung(ladder, definition.tier, currency)?;

        return Some(figure(
            Figure::Money,
            json!(rung),
            Some(catalog::currency_for(currency)),
        ));
    }

    let threshold = definition.threshold.filter(|_| definition.figure != Figure::None)?;

    Some(figure(definition.figure, json!(threshold), None))
}

/// A milestone in words: money in the reader's region, a rate, a run of months, days or weeks, or
/// a count (`Presenter::write`).
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "PHP casts the figure to int")]
pub fn write(figure: Option<&Value>, locale: &str, lines: &Translations) -> Option<String> {
    let figure = figure?;
    let value = as_float(&figure["value"]);
    let whole = value as i64;

    Some(match (&figure["currency"], figure["type"].as_str()) {
        (Value::String(currency), _) => money_in(whole, currency, locale, None),
        (_, Some("percent")) => percent(value, locale, false, 0),
        (_, Some("months")) => lines.choice("{1}1 month|[2,*]:count months", whole, &[]),
        (_, Some("days")) => lines.choice("{1}1 day|[2,*]:count days", whole, &[]),
        (_, Some("weeks")) => lines.choice("{1}1 week|[2,*]:count weeks", whole, &[]),
        _ => count(whole, locale),
    })
}

/// How far along the reader is towards a medal (`Presenter::progress`).
#[must_use]
pub fn progress(figure: Option<&Value>, now: Option<i64>) -> Option<Value> {
    let (figure, now) = (figure?, now?);
    let goal = &figure["value"];

    Some(json!({
        "now": now,
        "goal": goal,
        "unlocking": goal.as_i64().is_some_and(|goal| now >= goal),
    }))
}

/// What the reader reached, read off the column the row filled (`Presenter::reached`).
fn reached(achievement: &Achievement) -> Option<Value> {
    if let Some(percent) = achievement.percent.as_ref().and_then(Decimal::to_f64) {
        return Some(figure(Figure::Percent, json_float(percent), None));
    }

    let value = achievement.value?;

    Some(match &achievement.currency_code {
        None => figure(Figure::Count, json!(value), None),
        Some(currency) => figure(Figure::Money, json!(value), Some(currency)),
    })
}

fn figure(kind: Figure, value: Value, currency: Option<&str>) -> Value {
    json!({ "type": kind.as_str(), "value": value, "currency": currency })
}

/// The share of evaluated members holding each medal, as a percentage, or nothing while fewer than
/// `achievements.rarity_floor` have been evaluated. The same for everyone, cached for an hour
/// (`Rarity::shares`).
///
/// # Errors
///
/// Fails when the medals can't be read.
pub async fn shares() -> laravel::Result<HashMap<String, f64>> {
    // A PHP-written entry doesn't decode, so it reads as a miss.
    if let Some(shares) = cache::get::<HashMap<String, f64>>(SHARES_CACHE_KEY)
        .await
        .ok()
        .flatten()
    {
        return Ok(shares);
    }

    let shares = count_shares().await?;
    cache::put(SHARES_CACHE_KEY, &shares, 60.minutes()).await?;

    Ok(shares)
}

#[derive(FromRow)]
struct Holders {
    key: String,
    holders: i64,
}

#[allow(clippy::cast_precision_loss, reason = "member counts")]
async fn count_shares() -> laravel::Result<HashMap<String, f64>> {
    let evaluated: Option<i64> = db::table("achievements")
        .select([db::raw!("count(distinct user_id)").alias("evaluated")])
        .value("evaluated")
        .await?;
    let evaluated = evaluated.unwrap_or(0);
    if u64::try_from(evaluated).unwrap_or(0) < Achievements::current().await?.rarity_floor {
        return Ok(HashMap::new());
    }

    let holders: Vec<Holders> = db::table("achievements")
        .select((col("key"), db::raw!("count(distinct user_id)").alias("holders")))
        .group_by(["key"])
        .get()
        .await?;

    Ok(holders
        .into_iter()
        .map(|row| {
            (
                row.key,
                round_half_away_to(row.holders as f64 / evaluated as f64 * 100.0, 1),
            )
        })
        .collect())
}

/// Where a reader stands right now on the five tracks a page can read cheaply, keyed by track
/// (`Standing::for`). The money tracks only exist inside the history the sweep builds.
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn standing(user: &User, report: Option<&Report>) -> laravel::Result<HashMap<&'static str, i64>> {
    let months = ClosedMonths::of(user).await?;

    Ok(HashMap::from([
        ("visits", i64::from(user.longest_visit_streak)),
        ("visit_weeks", i64::from(user.longest_visit_week_streak)),
        ("transactions", months.counts.values().map(|counts| counts.total).sum()),
        ("categorized", months.categorized_run()),
        ("streaks", report.map_or(0, Report::streak_months)),
    ]))
}

/// The categorized run on its own, for the prompt that draws that one bar
/// (`Standing::categorized`).
///
/// # Errors
///
/// Fails when the transactions can't be read.
pub async fn categorized_standing(user: &User) -> laravel::Result<i64> {
    Ok(ClosedMonths::of(user).await?.categorized_run())
}

/// What the reader recorded in each closed month and how much was left uncategorized, keyed by
/// `Y-m`. The month in progress is left out: the sweep only awards closed months.
struct ClosedMonths {
    this_month: Date,
    counts: HashMap<String, Counts>,
}

impl ClosedMonths {
    async fn of(user: &User) -> laravel::Result<Self> {
        let this_month = laravel::now().date().first_of_month();
        let counts = history::monthly_counts(user, None, this_month)
            .await?
            .into_iter()
            .map(|row| (row.period.clone(), row))
            .collect();

        Ok(Self { this_month, counts })
    }

    /// Closed months in a row, ending with the last one, with everything categorized.
    fn categorized_run(&self) -> i64 {
        let mut month = self.this_month;
        let mut run = 0;

        loop {
            month = month.saturating_sub(1.month());
            match self.counts.get(&history::key_of(month)) {
                Some(counts) if counts.total > 0 && counts.uncategorized == 0 => run += 1,
                _ => return run,
            }
        }
    }
}

/// The rung a track is working towards, named and with the figure to reach, for the chrome's
/// challenges (`Challenges::medal`).
#[must_use]
pub fn challenge_medal(definition: &Definition, currency: &str, now: Option<i64>, lines: &Translations) -> Value {
    let figure = milestone(definition, currency);
    let progress = progress(figure.as_ref(), now);

    json!({
        "key": definition.key,
        "track": definition.track,
        "rarity": definition.rarity.as_str(),
        "icon": definition.icon,
        "name": lines.get(definition.name),
        "figure": figure,
        "progress": progress,
    })
}
