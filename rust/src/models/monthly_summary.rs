//! The `monthly_summaries` table: `App\Models\MonthlySummary`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::enums::MonthlySummaryCard;
use crate::models::{Space, User, php_date, php_json};
use crate::support::dates::{add_months_overflowing, year_month};

/// A frozen report of one closed month. Everything a reader sees comes out of `payload`: nothing
/// recomputes, so a figure shared on a Tuesday still reads the same on Friday. Serializes without
/// `space_id` and `share_token`, as the PHP model hides them.
#[model]
pub struct MonthlySummary {
    pub id: Uuid,
    pub user_id: Uuid,
    #[serde(skip)]
    pub space_id: Uuid,
    /// `Y-m` of the closed month.
    pub period: String,
    #[serde(serialize_with = "php_json::serialize")]
    pub payload: Value,
    pub ai_analysis: Option<String>,
    #[serde(serialize_with = "php_date::serialize")]
    pub ai_generated_at: Option<Timestamp>,
    pub card: MonthlySummaryCard,
    #[default]
    pub complete: bool,
    #[serde(skip)]
    pub share_token: Option<String>,
    #[serde(serialize_with = "php_date::serialize")]
    pub shared_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub sent_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub dismissed_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "php_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Space>,
}

impl MonthlySummary {
    /// A dotted path out of the frozen payload, as `data_get` reads it (`figure`).
    #[must_use]
    pub fn figure(&self, path: &str) -> &Value {
        figure(&self.payload, path)
    }
}

/// `data_get($payload, $path)`: `null` where the path leads nowhere.
#[must_use]
pub fn figure<'a>(payload: &'a Value, path: &str) -> &'a Value {
    path.split('.')
        .try_fold(payload, |value, key| match value {
            Value::Object(map) => map.get(key),
            Value::Array(items) => key.parse::<usize>().ok().and_then(|index| items.get(index)),
            _ => None,
        })
        .unwrap_or(&Value::Null)
}

/// `Database\Factories\MonthlySummaryFactory`: last month, sent to nobody yet.
#[factory(MonthlySummary)]
pub struct MonthlySummaryFactory;

impl MonthlySummaryFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<MonthlySummary> {
        let period = year_month(add_months_overflowing(laravel::now().date(), -1));

        create!(MonthlySummary {
            user: User::factory(),
            space: Space::factory(),
            payload: json!({ "period": period, "currency": "EUR", "complete": true, "has_history": true }),
            period,
            card: MonthlySummaryCard::SavingsRate,
            complete: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_read_dotted_paths_and_fall_back_to_null() {
        let payload = json!({ "goal": { "name": "Japan" }, "net_worth": { "history": [{ "value": 3 }] } });

        assert_eq!(figure(&payload, "goal.name"), "Japan");
        assert_eq!(figure(&payload, "net_worth.history.0.value"), 3);
        assert!(figure(&payload, "goal.percent").is_null());
        assert!(figure(&payload, "nothing.here").is_null());
    }
}
