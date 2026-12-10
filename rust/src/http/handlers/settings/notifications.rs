//! `App\Http\Controllers\Settings\NotificationPreferenceController`: the notifications page, the
//! account-wide switches, and the per-budget and per-goal ones.

use std::collections::BTreeMap;

use laravel::feature::HasFeatures;
use laravel::inertia::{self, Page, props};
use laravel::model::{Fill, update};
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, Sometimes, ValidRequest, ValidatesRequest};
use serde_json::json;

use crate::features;
use crate::http::redirects::back;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Budget, BudgetPolicy, SavingsGoal, SavingsGoalPolicy, User, UserSetting};

/// The notification keys the page sends, each with the `user_settings` column it switches:
/// `PREFERENCES`.
const PREFERENCES: [&str; 10] = [
    "bank_transactions_synced",
    "inactive_no_bank",
    "monthly_summary",
    "achievements",
    "marketing",
    "budget_new_transaction",
    "budget_close_to_limit",
    "budget_over_limit",
    "savings_goal_month_end_reminder",
    "forecast_alert_email",
];

/// The keys only users with the `Forecast` flag see and may change.
const FORECAST_PREFERENCES: [&str; 1] = ["forecast_alert_email"];

// @parity form-request:App\Http\Requests\Settings\UpdateNotificationPreferencesRequest
#[laravel::input]
pub struct NotificationPreferences {
    #[validate(required)]
    notifications: BTreeMap<String, bool>,
}

impl ValidatesRequest for NotificationPreferences {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let forecast = user.features().active(features::forecast).await?;
        let keys = PREFERENCES
            .into_iter()
            .filter(|key| forecast || !FORECAST_PREFERENCES.contains(key));

        Ok(rules.field("notifications", [Rule::allowed_keys(keys)]))
    }
}

/// The columns the submitted keys switch; the ones left out keep their value, or the database
/// default on a new row.
#[derive(Fill)]
#[fills(UserSetting)]
struct NotificationColumns {
    notify_on_bank_transactions_synced: Sometimes<bool>,
    notify_on_inactive_no_bank: Sometimes<bool>,
    notify_monthly_summary: Sometimes<bool>,
    notify_achievements: Sometimes<bool>,
    notify_marketing: Sometimes<bool>,
    budget_notify_on_new_transaction: Sometimes<bool>,
    budget_notify_on_close_to_limit: Sometimes<bool>,
    budget_notify_on_over_limit: Sometimes<bool>,
    savings_goal_notify_on_month_end_reminder: Sometimes<bool>,
    forecast_notify_email: Sometimes<bool>,
}

impl NotificationColumns {
    fn from_preferences(preferences: &BTreeMap<String, bool>) -> Self {
        let pick = |key: &str| match preferences.get(key) {
            Some(&enabled) => Sometimes::Present(enabled),
            None => Sometimes::Missing,
        };

        Self {
            notify_on_bank_transactions_synced: pick("bank_transactions_synced"),
            notify_on_inactive_no_bank: pick("inactive_no_bank"),
            notify_monthly_summary: pick("monthly_summary"),
            notify_achievements: pick("achievements"),
            notify_marketing: pick("marketing"),
            budget_notify_on_new_transaction: pick("budget_new_transaction"),
            budget_notify_on_close_to_limit: pick("budget_close_to_limit"),
            budget_notify_on_over_limit: pick("budget_over_limit"),
            savings_goal_notify_on_month_end_reminder: pick("savings_goal_month_end_reminder"),
            forecast_notify_email: pick("forecast_alert_email"),
        }
    }
}

// @parity form-request:App\Http\Requests\Settings\UpdateBudgetNotificationPreferencesRequest
#[laravel::input(fills = Budget)]
#[validate(anyone)]
pub struct BudgetNotifications {
    notify_on_new_transaction: Sometimes<bool>,
    notify_on_close_to_limit: Sometimes<bool>,
    notify_on_over_limit: Sometimes<bool>,
}

// @parity form-request:App\Http\Requests\Settings\UpdateSavingsGoalNotificationPreferencesRequest
#[laravel::input(fills = SavingsGoal)]
#[validate(anyone)]
pub struct SavingsGoalNotifications {
    #[validate(required)]
    notify_on_month_end_reminder: bool,
}

// @parity route:GET /settings/notifications
// @parity inertia:settings/notifications
pub async fn index(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Page> {
    user.load(User::setting).await?;
    let setting = user.setting.as_ref();
    // Archived budgets and goals send nothing, so they have nothing to configure here.
    let budgets: Vec<_> = Budget::query()
        .filter(Budget::user_id.eq(user.id) & Budget::active())
        .order_by(Budget::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|budget| {
            json!({
                "id": budget.id,
                "name": budget.name,
                "notify_on_new_transaction": budget.notify_on_new_transaction,
                "notify_on_close_to_limit": budget.notify_on_close_to_limit,
                "notify_on_over_limit": budget.notify_on_over_limit,
            })
        })
        .collect();
    let monthly_savings_goals: Vec<_> = SavingsGoal::query()
        .filter(
            SavingsGoal::user_id.eq(user.id)
                & SavingsGoal::monthly()
                & SavingsGoal::not_deleted()
                & SavingsGoal::not_archived(),
        )
        .order_by(SavingsGoal::name.asc())
        .get()
        .await?
        .into_iter()
        .map(|goal| {
            json!({
                "id": goal.id,
                "name": goal.name,
                "notify_on_month_end_reminder": goal.notify_on_month_end_reminder,
            })
        })
        .collect();

    let mut props = props! {
        "notifyOnBankTransactionsSynced" => user.wants_bank_transactions_synced_email(),
        "notifyOnInactiveNoBank" => user.wants_inactive_no_bank_email(),
        "notifyMonthlySummary" => user.wants_monthly_summary_email(),
        "notifyAchievements" => user.wants_achievements_email(),
        "notifyMarketing" => user.wants_marketing_emails(),
        "budgetDefaults" => json!({
            "notify_on_new_transaction": setting.is_some_and(|setting| setting.budget_notify_on_new_transaction),
            "notify_on_close_to_limit": setting.is_none_or(|setting| setting.budget_notify_on_close_to_limit),
            "notify_on_over_limit": setting.is_none_or(|setting| setting.budget_notify_on_over_limit),
        }),
        "budgets" => budgets,
        "savingsGoalReminderDefault" => user.wants_savings_goal_reminders_by_default(),
        "monthlySavingsGoals" => monthly_savings_goals,
    };
    // Absent with the flag off, so the page renders as it always did.
    if user.features().active(features::forecast).await? {
        props = props.with("notifyForecastAlerts", user.wants_forecast_alert_email());
    }

    Ok(inertia::render("settings/notifications", props))
}

// @parity route:PATCH /settings/notifications
pub async fn update(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<NotificationPreferences>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    UserSetting::update_or_create(
        UserSetting::user_id.eq(user.id),
        NotificationColumns::from_preferences(&form.notifications),
    )
    .await?;

    Ok(back(&request))
}

// @parity route:PATCH /settings/notifications/budgets/{budget}
pub async fn update_budget(
    Authenticated(user): Authenticated<User>,
    mut budget: Budget,
    request: Request,
) -> laravel::Result<Redirect> {
    if budget.is_deleted() {
        laravel::abort!(404);
    }
    let form: BudgetNotifications = request.validate().await?;
    user.authorize(BudgetPolicy::update, &budget).await?;

    update!(budget { ..form }).await?;

    Ok(back(&request))
}

// @parity route:PATCH /settings/notifications/savings-goals/{savingsGoal}
pub async fn update_savings_goal(
    Authenticated(user): Authenticated<User>,
    mut savings_goal: SavingsGoal,
    request: Request,
) -> laravel::Result<Redirect> {
    if savings_goal.is_deleted() {
        laravel::abort!(404);
    }
    let form: SavingsGoalNotifications = request.validate().await?;
    user.authorize(SavingsGoalPolicy::update, &savings_goal).await?;

    update!(savings_goal { ..form }).await?;

    Ok(back(&request))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key the request may send switches exactly one column.
    #[test]
    fn every_preference_switches_one_column() {
        for key in PREFERENCES {
            let columns = NotificationColumns::from_preferences(&BTreeMap::from([(key.to_owned(), false)]));
            let switched = [
                columns.notify_on_bank_transactions_synced,
                columns.notify_on_inactive_no_bank,
                columns.notify_monthly_summary,
                columns.notify_achievements,
                columns.notify_marketing,
                columns.budget_notify_on_new_transaction,
                columns.budget_notify_on_close_to_limit,
                columns.budget_notify_on_over_limit,
                columns.savings_goal_notify_on_month_end_reminder,
                columns.forecast_notify_email,
            ]
            .into_iter()
            .filter(|column| !column.is_missing())
            .count();

            assert_eq!(switched, 1, "{key}");
        }
    }
}
