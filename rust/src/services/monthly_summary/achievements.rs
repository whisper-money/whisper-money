//! `AchievementsSection`: the medals half of the monthly report, what the month earned and what
//! is within reach now. Worked out when the report is read rather than frozen into the payload:
//! "how far off the next one is" is a figure of today.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::report::strong;
use super::{as_float, as_int};
use crate::locale::Translations;
use crate::mail::markdown::escape;
use crate::models::{Achievement, MonthlySummary, User, figure};
use crate::services::achievements::catalog::{self, Definition};
use crate::services::achievements::progress::{self, Report};
use crate::support::dates::month_name;
use crate::support::number_format::{count, money_in, percent};

/// Three at most: this is the tail of a report, not the progress screen.
const SUGGESTIONS: usize = 3;

/// The report's `achievements` prop: `{title, lines}` groups, `None` when neither half has
/// anything to say (`AchievementsSection::for`).
///
/// # Errors
///
/// Fails when the medals or the transactions behind the standing can't be read.
pub async fn for_summary(user: &User, summary: &MonthlySummary, language: &str) -> laravel::Result<Option<Value>> {
    let earned: Vec<Achievement> = user.achievements().order_by(Achievement::key.asc()).get().await?;
    let currency = catalog::currency_for(&user.currency_code);
    // Milestones are figures, so they follow the reader's region, not the sentences' language.
    let format_locale = user.formatting_locale();
    let lines = Translations::of(language);

    let groups: Vec<Value> = [
        unlocked(&earned, summary, currency, language, &format_locale, &lines),
        next(user, &earned, summary, currency, &format_locale, &lines).await?,
    ]
    .into_iter()
    .flatten()
    .collect();

    Ok((!groups.is_empty()).then(|| Value::Array(groups)))
}

/// The medals the reported month earned.
fn unlocked(
    earned: &[Achievement],
    summary: &MonthlySummary,
    currency: &str,
    language: &str,
    format_locale: &str,
    lines: &Translations,
) -> Option<Value> {
    let month = summary.period_start();
    let written: Vec<String> = earned
        .iter()
        .filter(|achievement| achievement.achieved_on == month)
        .filter_map(|achievement| catalog::find(&achievement.key))
        .map(|definition| {
            let name = strong(&lines.get(definition.name));
            match write(progress::milestone(definition, currency).as_ref(), format_locale, lines) {
                None => format!("{name}."),
                Some(milestone) => lines.line_with(
                    ":name, :milestone.",
                    &[("name", &name), ("milestone", &escape(&milestone))],
                ),
            }
        })
        .collect();

    (!written.is_empty()).then(|| {
        json!({
            "title": lines.line_with("What you unlocked in :month", &[("month", month_name(month, language))]),
            "lines": written,
        })
    })
}

/// The medals closest to falling, nearest first, and only those whose distance can be named.
async fn next(
    user: &User,
    earned: &[Achievement],
    summary: &MonthlySummary,
    currency: &str,
    format_locale: &str,
    lines: &Translations,
) -> laravel::Result<Option<Value>> {
    let figures = figures(user, summary).await?;
    let keys: HashSet<String> = earned.iter().map(|achievement| achievement.key.clone()).collect();
    let next = catalog::next(&keys);
    let mut candidates: Vec<(f64, String)> = Vec::new();

    for track in tracks_in_catalog_order() {
        let Some(definition) = next.get(track) else {
            continue;
        };
        let (Some(goal), Some(&now)) = (progress::milestone(definition, currency), figures.get(track)) else {
            continue;
        };
        let target = as_float(&goal["value"]);
        // Past the threshold the medal lands on tonight's sweep; at zero or below there is no
        // distance worth naming.
        if now <= 0.0 || now >= target {
            continue;
        }
        candidates.push((now / target, next_line(definition, &goal, now, format_locale, lines)));
    }

    // Nearest first, as a share of the way there: the tracks count different things.
    candidates.sort_by(|left, right| right.0.total_cmp(&left.0));
    let written: Vec<String> = candidates.into_iter().take(SUGGESTIONS).map(|(_, line)| line).collect();

    Ok((!written.is_empty()).then(|| json!({ "title": lines.get("What you can unlock next"), "lines": written })))
}

/// The tracks in the order the catalog first lists them, as `groupBy` keeps them.
fn tracks_in_catalog_order() -> Vec<&'static str> {
    let mut tracks: Vec<&'static str> = Vec::new();
    for definition in &catalog::ALL {
        if !tracks.contains(&definition.track) {
            tracks.push(definition.track);
        }
    }
    tracks
}

/// Where the reader stands per track: the counted tracks off the standing, the money ones off the
/// frozen payload when its currency is the ladder's own.
#[allow(clippy::cast_precision_loss, reason = "counts and minor units fit an f64")]
async fn figures(user: &User, summary: &MonthlySummary) -> laravel::Result<HashMap<&'static str, f64>> {
    let report = Report::of(&summary.period, &summary.payload);
    let mut figures: HashMap<&'static str, f64> = progress::standing(user, Some(&report))
        .await?
        .into_iter()
        .map(|(track, value)| (track, value as f64))
        .collect();
    figures.insert(
        "savings_rate",
        as_float(figure(&summary.payload, "cashflow.savings_rate")),
    );

    let currency = match figure(&summary.payload, "currency") {
        Value::String(code) => code.to_uppercase(),
        _ => String::new(),
    };
    // Across currencies the comparison would be pesos against euros, so it is not made.
    if catalog::currency_for(&currency) == currency {
        figures.insert(
            "net_worth",
            as_int(figure(&summary.payload, "net_worth.current")) as f64,
        );
        figures.insert(
            "monthly_saving",
            as_int(figure(&summary.payload, "cashflow.net")) as f64,
        );
    }

    Ok(figures)
}

#[allow(clippy::cast_possible_truncation, reason = "the remainder of whole figures")]
fn next_line(definition: &Definition, goal: &Value, now: f64, format_locale: &str, lines: &Translations) -> String {
    let mut remaining = goal.clone();
    let left = as_float(&goal["value"]) - now;
    remaining["value"] = if goal["value"].is_i64() && left.fract() == 0.0 {
        json!(left as i64)
    } else {
        json!(left)
    };

    lines.line_with(
        ":name, :milestone. :remaining to go.",
        &[
            ("name", &strong(&lines.get(definition.name))),
            (
                "milestone",
                &escape(&write(Some(goal), format_locale, lines).unwrap_or_default()),
            ),
            (
                "remaining",
                &strong(&write(Some(&remaining), format_locale, lines).unwrap_or_default()),
            ),
        ],
    )
}

/// A milestone in words: money in the reader's region, a rate, a run of months, days or weeks, or
/// a count (`Presenter::write`).
#[allow(clippy::cast_possible_truncation, reason = "PHP casts the figure to int")]
fn write(figure: Option<&Value>, locale: &str, lines: &Translations) -> Option<String> {
    let figure = figure?;
    let value = as_float(&figure["value"]);
    let whole = value as i64;

    Some(match (&figure["currency"], figure["type"].as_str()) {
        (Value::String(currency), _) => money_in(whole, currency, locale, None),
        (_, Some("percent")) => percent(value, locale, false, 0),
        (_, Some("months")) => choice(lines, "{1}1 month|[2,*]:count months", whole),
        (_, Some("days")) => choice(lines, "{1}1 day|[2,*]:count days", whole),
        (_, Some("weeks")) => choice(lines, "{1}1 week|[2,*]:count weeks", whole),
        _ => count(whole, locale),
    })
}

/// `trans_choice()` over a `{1}one|[2,*]many` line: the first form for exactly one, the second
/// otherwise, `:count` written as the bare number.
fn choice(lines: &Translations, key: &str, value: i64) -> String {
    let line = lines.get(key);
    let mut forms = line.split('|').map(|form| {
        form.split_once('}')
            .or_else(|| form.split_once(']'))
            .map_or(form, |(_, text)| text)
    });
    let one = forms.next().unwrap_or_default();
    let many = forms.next().unwrap_or(one);

    (if value == 1 { one } else { many }).replace(":count", &value.to_string())
}
