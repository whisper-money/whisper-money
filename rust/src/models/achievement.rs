use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::models::concerns::SoftDeletes;
use crate::models::{Space, User, decimal_number, model_date};

/// A row of `achievements`: one medal a user has earned. It is written once and never revoked.
/// `achieved_on` is the first day of the month it happened.
///
/// Which column holds the figure says how to read it: `value` with a `currency_code` is money in
/// minor units, `percent` a rate, and `value` alone a plain count.
#[model]
pub struct Achievement {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub key: String,
    pub achieved_on: Date,
    pub value: Option<i64>,
    #[serde(serialize_with = "decimal_number::serialize_option")]
    pub percent: Option<Decimal>,
    pub currency_code: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
}

/// `Database\Factories\AchievementFactory`: a net-worth milestone reached six months ago.
#[factory(Achievement)]
pub struct AchievementFactory;

impl AchievementFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<Achievement> {
        // Carbon's `subMonths` overflows where jiff clamps: six months before December 31 is
        // July 1 in PHP, so the month after a shorter one.
        let today = laravel::time::today();
        let month = today.first_of_month().saturating_sub(6.months());
        let six_months_ago = if today.day() > month.days_in_month() {
            month.saturating_add(1.months())
        } else {
            month
        };

        create!(Achievement {
            user: User::factory(),
            space: Space::factory(),
            key: "net_worth.2",
            achieved_on: six_months_ago,
            value: 2_590_000_i64,
            currency_code: "EUR",
        })
    }

    #[must_use]
    pub fn key(self, key: &str) -> Self {
        let key = key.to_owned();
        self.state(move |achievement, _| achievement.key(&key))
    }
}
