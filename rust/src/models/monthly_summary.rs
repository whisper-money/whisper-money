//! The `monthly_summaries` table: `App\Models\MonthlySummary`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::enums::MonthlySummaryCard;
use crate::models::{Space, User, model_date, array_json};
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
    #[serde(serialize_with = "array_json::serialize")]
    pub payload: Value,
    pub ai_analysis: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub ai_generated_at: Option<Timestamp>,
    pub card: MonthlySummaryCard,
    #[default]
    pub complete: bool,
    #[serde(skip)]
    pub share_token: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub shared_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub sent_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub dismissed_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Space>,
}

impl MonthlySummary {
    /// The reader's summaries that went out, newest month first.
    pub fn sent_to(user: &User) -> laravel::db::Builder<Self> {
        Self::query()
            .filter(Self::user_id.eq(user.id) & Self::sent_at.is_not_null())
            .order_by(Self::period.desc())
    }

    /// The first day of the month the summary reports on (`periodStart`). The column is always
    /// `Y-m`; a row that isn't reads as the first month there is rather than failing a page.
    #[must_use]
    pub fn period_start(&self) -> Date {
        format!("{}-01", self.period).parse().unwrap_or(Date::MIN)
    }

    /// A dotted path out of the frozen payload, as `data_get` reads it (`figure`).
    #[must_use]
    pub fn figure(&self, path: &str) -> &Value {
        figure(&self.payload, path)
    }

    /// Mints the public link on first use (`mintShareToken`): a summary nobody asked to share has
    /// no public URL at all.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be written.
    pub async fn mint_share_token(&mut self) -> laravel::Result<String> {
        if self.share_token.is_none() {
            update!(self {
                share_token: Some(laravel::str::random(48)),
                shared_at: Some(laravel::now().timestamp()),
            })
            .await?;
        }

        Ok(self.share_token.clone().unwrap_or_default())
    }

    /// Withdraws the public link (`revokeShareToken`).
    ///
    /// # Errors
    ///
    /// Fails when the row can't be written.
    pub async fn revoke_share_token(&mut self) -> laravel::Result<()> {
        update!(self {
            share_token: None,
            shared_at: None,
        })
        .await?;

        Ok(())
    }

    /// Puts the dashboard notice away, on every device (`dismiss`).
    ///
    /// # Errors
    ///
    /// Fails when the row can't be written.
    pub async fn dismiss(&mut self) -> laravel::Result<()> {
        update!(self {
            dismissed_at: Some(crate::support::dates::now_seconds()?),
        })
        .await?;

        Ok(())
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

/// `Database\Factories\MonthlySummaryFactory`: last month, sent to nobody yet, with every section
/// of the payload filled.
#[factory(MonthlySummary)]
pub struct MonthlySummaryFactory;

impl MonthlySummaryFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<MonthlySummary> {
        create!(MonthlySummary {
            user: User::factory(),
            space: Space::factory(),
            period: months_from_now(-1),
            payload: sample_payload(),
            card: MonthlySummaryCard::SavingsRate,
            complete: true,
        })
    }

    #[must_use]
    pub fn sent(self) -> Self {
        self.state(|summary, _| summary.sent_at(Some(laravel::now().timestamp())))
    }

    #[must_use]
    pub fn dismissed(self) -> Self {
        self.state(|summary, _| summary.dismissed_at(Some(laravel::now().timestamp())))
    }
}

/// `now()->addMonths($months)->format('Y-m')`, which overflows like Carbon does.
fn months_from_now(months: i32) -> String {
    year_month(add_months_overflowing(laravel::now().date(), months))
}

/// The factory's payload, every section filled.
fn sample_payload() -> Value {
    let history: Vec<Value> = (0..=12)
        .rev()
        .map(|ago: i32| json!({ "month": months_from_now(-(ago + 1)), "value": 13_500_000 + (12 - ago) * 210_000 }))
        .collect();
    let rates = [11.2, 18.4, 9.6, 4.1, 12.0, 21.5, 16.8, 24.0, 27.2, 30.4, 32.8, 35.5];
    let rate_history: Vec<Value> = (0..12)
        .map(|index: i32| json!({ "month": months_from_now(index - 12), "rate": rates[index as usize] }))
        .collect();

    json!({
        "period": months_from_now(-1),
        "currency": "EUR",
        "complete": true,
        "has_history": true,
        "net_worth": {
            "current": 16_022_305, "previous": 15_705_805, "diff": 316_500,
            "diff_percent": 2.0, "year_percent": 18.4, "history": history,
        },
        "cashflow": {
            "income": 385_000, "expense": 248_195, "net": 136_805, "savings_rate": 35.5,
            "previous": { "income": 385_000, "expense": 258_800, "net": 126_200, "savings_rate": 32.8 },
            "expense_change_percent": -4.1,
        },
        "savings_rate_history": rate_history,
        "streak_months": 5,
        "best_savings_rate_in_year": true,
        "categories": {
            "total": 248_195, "count": 14, "top_share": 69.9,
            "top": [
                { "name": "Housing", "amount": 89_000, "share": 35.9, "previous_amount": 81_200, "change_percent": 9.6 },
                { "name": "Groceries", "amount": 50_240, "share": 20.2, "previous_amount": 42_000, "change_percent": 19.6 },
                { "name": "Restaurants", "amount": 34_115, "share": 13.8, "previous_amount": 38_944, "change_percent": -12.4 },
            ],
        },
        "biggest_drop": { "name": "Restaurants", "amount": 34_115, "previous_amount": 38_944, "change_percent": -12.4 },
        "invested": { "contributed": 3_874_025, "value": 4_698_025, "gain": 824_000, "currency": "EUR" },
        "budgets": { "total": 6, "met": 4, "overspent": [
            { "name": "Groceries", "over_by": 8240 },
            { "name": "Leisure", "over_by": 3110 },
        ]},
        "goal": {
            "name": "Trip to Japan", "saved": 310_000, "target": 500_000, "percent": 62.0,
            "monthly_pace": 40_000, "eta_month": months_from_now(5),
        },
        "todos": {
            "uncategorised": { "count": 12, "amount": 21_480 },
            "rule_suggestions": { "count": 3, "transactions": 41 },
            "expiring_connections": [{ "bank": "BBVA", "days": 6 }],
        },
        "account_names": ["BBVA · Salary account", "MyInvestor · Funds"],
    })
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
