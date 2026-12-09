use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::concerns::SoftDeletes;
use crate::models::{DashboardWidget, User, php_date};

/// A row of `dashboards`: one the user put together from widgets. The system dashboard every user
/// starts with is not one of these: it is what a null `users.default_dashboard_id` means.
#[model]
pub struct Dashboard {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    #[default]
    pub position: u32,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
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
