//! `App\Services\MonthlySummary\CardPicker`: the shareable card a month earns. The first rule
//! that holds wins, ranked by how much the figure is worth publishing; the spending split closes
//! the list, so nobody is left without a card.

use serde_json::Value;

use super::{as_bool, as_float, as_int};
use crate::enums::MonthlySummaryCard;
use crate::models::figure;

/// Months of positive cashflow before a streak is worth a card of its own.
const STREAK_THRESHOLD: i64 = 3;

/// Yearly net worth growth that earns the net worth card, in percent.
const NET_WORTH_THRESHOLD: f64 = 10.0;

/// What the reader had to be worth a year ago for that growth to mean anything, in minor units.
const NET_WORTH_MEANINGFUL_BASE: i64 = 100_000;

/// The card for the month, or `None` when it has nothing to say (`pick`).
#[must_use]
pub fn pick(payload: &Value, previous_goal_percent: Option<f64>) -> Option<MonthlySummaryCard> {
    if !has_anything_to_say(payload) {
        return None;
    }

    let has_history = as_bool(figure(payload, "has_history"));

    Some(
        MonthlySummaryCard::ALL
            .into_iter()
            .find(|card| holds(*card, payload, previous_goal_percent) && (has_history || card.works_without_history()))
            .unwrap_or(MonthlySummaryCard::SpendingSplit),
    )
}

/// The remaining cards the month can draw, in the same order (`alternatives`).
#[must_use]
pub fn alternatives(payload: &Value, chosen: Option<MonthlySummaryCard>) -> Vec<MonthlySummaryCard> {
    let has_history = as_bool(figure(payload, "has_history"));

    MonthlySummaryCard::ALL
        .into_iter()
        .filter(|card| {
            Some(*card) != chosen && (has_history || card.works_without_history()) && can_draw(*card, payload)
        })
        .collect()
}

/// Whether the month has the figures the card needs (`canDraw`).
#[must_use]
pub fn can_draw(card: MonthlySummaryCard, payload: &Value) -> bool {
    match card {
        MonthlySummaryCard::Streak => as_int(figure(payload, "streak_months")) > 0,
        MonthlySummaryCard::SavingsRate => as_float(figure(payload, "cashflow.savings_rate")) > 0.0,
        MonthlySummaryCard::SavingsGoal => !figure(payload, "goal.percent").is_null(),
        MonthlySummaryCard::NetWorth => as_int(figure(payload, "net_worth.current")) != 0,
        MonthlySummaryCard::SpendingSplit => as_int(figure(payload, "categories.total")) > 0,
    }
}

/// `ranked()`: whether the card's rule holds this month.
fn holds(card: MonthlySummaryCard, payload: &Value, previous_goal_percent: Option<f64>) -> bool {
    match card {
        MonthlySummaryCard::Streak => as_int(figure(payload, "streak_months")) >= STREAK_THRESHOLD,
        MonthlySummaryCard::SavingsRate => as_bool(figure(payload, "best_savings_rate_in_year")),
        MonthlySummaryCard::SavingsGoal => goal_is_newsworthy(payload, previous_goal_percent),
        MonthlySummaryCard::NetWorth => net_worth_grew_meaningfully(payload),
        MonthlySummaryCard::SpendingSplit => true,
    }
}

fn net_worth_grew_meaningfully(payload: &Value) -> bool {
    let year_ago = as_int(figure(payload, "net_worth.history.0.value"));

    as_float(figure(payload, "net_worth.year_percent")) > NET_WORTH_THRESHOLD && year_ago >= NET_WORTH_MEANINGFUL_BASE
}

/// A goal earns the card when it finishes, or when it crosses a ten-percent mark since last month.
#[allow(clippy::cast_possible_truncation, reason = "PHP's (int) cast truncates")]
fn goal_is_newsworthy(payload: &Value, previous_goal_percent: Option<f64>) -> bool {
    let percent = figure(payload, "goal.percent");
    if percent.is_null() {
        return false;
    }

    let percent = as_float(percent);
    if percent >= 100.0 {
        return true;
    }

    previous_goal_percent.is_some_and(|previous| (percent as i64) / 10 > (previous as i64) / 10)
}

fn has_anything_to_say(payload: &Value) -> bool {
    as_int(figure(payload, "cashflow.income")) > 0 || as_int(figure(payload, "categories.total")) > 0
}
