use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::ChartColorScheme;
use crate::models::{User, model_date};

/// A row of `user_settings`: the user's chart and notification preferences, at most one per user.
///
/// A user without a row reads every preference as its default; the `User::wants_*` helpers do
/// that, so read preferences through them.
#[model]
pub struct UserSetting {
    pub id: Uuid,
    pub user_id: Uuid,
    #[default]
    pub chart_color_scheme: ChartColorScheme,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[default]
    pub include_loans_in_net_worth_chart: bool,
    #[default]
    pub include_real_estate_in_net_worth_chart: bool,
    #[default]
    pub notify_on_bank_transactions_synced: bool,
    #[default]
    pub budget_notify_on_new_transaction: bool,
    #[default]
    pub budget_notify_on_close_to_limit: bool,
    #[default]
    pub budget_notify_on_over_limit: bool,
    #[default]
    pub notify_on_inactive_no_bank: bool,
    #[default]
    pub notify_monthly_summary: bool,
    #[default]
    pub notify_achievements: bool,
    #[default]
    pub notify_marketing: bool,
    #[default]
    pub savings_goal_notify_on_month_end_reminder: bool,
    #[default]
    pub forecast_notify_email: bool,

    #[belongs_to]
    pub user: BelongsTo<User>,
}

/// `Database\Factories\UserSettingFactory`: the PHP factory's defaults, which differ from the
/// table's for the two net-worth chart switches.
#[factory(UserSetting)]
pub struct UserSettingFactory;

impl UserSettingFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<UserSetting> {
        create!(UserSetting {
            user: User::factory(),
            chart_color_scheme: ChartColorScheme::Colorful,
            include_loans_in_net_worth_chart: true,
            include_real_estate_in_net_worth_chart: true,
            notify_on_bank_transactions_synced: true,
            notify_on_inactive_no_bank: true,
            budget_notify_on_new_transaction: false,
            budget_notify_on_close_to_limit: true,
            budget_notify_on_over_limit: true,
            forecast_notify_email: true,
        })
    }

    #[must_use]
    pub fn with_scheme(self, scheme: ChartColorScheme) -> Self {
        self.state(move |setting, _| setting.chart_color_scheme(scheme))
    }
}
