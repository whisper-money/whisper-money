use laravel::auth::{Access, policy};
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::concerns::SoftDeletes;
use crate::models::{DashboardWidget, User, model_date};

/// A row of `dashboards`: one the user put together from widgets. The system dashboard every user
/// starts with is not one of these: it is what a null `users.default_dashboard_id` means.
#[model]
pub struct Dashboard {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    #[default]
    pub position: u32,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
    #[has_many]
    pub widgets: HasMany<DashboardWidget>,
}

impl Dashboard {
    /// How many dashboards a user may keep.
    pub const MAX_PER_USER: usize = 20;

    /// How many widgets one dashboard may hold.
    pub const MAX_WIDGETS: usize = 50;
}

/// Dashboards belong to one user and nobody else sees or edits them. Building them is part of the
/// paid plan; deleting stays open to the owner, so a user who left the plan can still clean up.
pub struct DashboardPolicy;

// @parity policy:App\Policies\DashboardPolicy
#[policy]
impl DashboardPolicy {
    pub fn view(user: &User, dashboard: &Dashboard) -> bool {
        Self::owns(user, dashboard)
    }

    pub async fn create(user: &User) -> laravel::Result<Access> {
        Self::on_plan(user).await
    }

    pub async fn update(user: &User, dashboard: &Dashboard) -> laravel::Result<Access> {
        if !Self::owns(user, dashboard) {
            return Ok(Access::from(false));
        }

        Self::on_plan(user).await
    }

    /// Read the data of the user widgets on it: off the paid plan every widget is a placeholder.
    pub async fn read_widget_data(user: &User, dashboard: &Dashboard) -> laravel::Result<Access> {
        Self::update(user, dashboard).await
    }

    pub fn delete(user: &User, dashboard: &Dashboard) -> bool {
        Self::owns(user, dashboard)
    }

    /// Removing a widget is cleanup too, open to the owner without a plan.
    pub fn remove_widget(user: &User, dashboard: &Dashboard) -> bool {
        Self::owns(user, dashboard)
    }
}

impl DashboardPolicy {
    fn owns(user: &User, dashboard: &Dashboard) -> bool {
        user.id == dashboard.user_id
    }

    /// `create`, shared with the widget policy: the paid plan, or a translated refusal.
    pub(crate) async fn on_plan(user: &User) -> laravel::Result<Access> {
        if user.has_pro_plan().await? {
            return Ok(Access::allow());
        }

        Ok(Access::deny(
            Translations::of(&current_language()).get("Custom dashboards are part of the Standard plan."),
        ))
    }
}

/// `Database\Factories\DashboardFactory`.
#[factory(Dashboard)]
pub struct DashboardFactory;

impl DashboardFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Dashboard> {
        create!(Dashboard {
            user: User::factory(),
            name: fake.words(2),
            position: 0_u32,
        })
    }
}
