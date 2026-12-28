//! The `category_corrections` table: `App\Models\CategoryCorrection`.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::CategorySource;
use crate::models::{Transaction, User, decimal_number, model_date};

/// A row of `category_corrections`: the user moving a transaction out of the category a rule, the
/// AI or the bank gave it, which the AI learns from.
#[model]
pub struct CategoryCorrection {
    pub id: Uuid,
    pub user_id: Uuid,
    pub transaction_id: Uuid,
    pub from_category_id: Option<Uuid>,
    pub to_category_id: Option<Uuid>,
    pub source: CategorySource,
    #[serde(serialize_with = "decimal_number::serialize_option")]
    pub confidence: Option<Decimal>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub transaction: BelongsTo<Transaction>,
}

/// A confidence as `randomFloat(3, min, 1)` gives it: three places at most.
pub(crate) fn fake_confidence(fake: &mut Faker, min: f64) -> Decimal {
    format!("{:.3}", fake.float(min..=1.0))
        .parse()
        .expect("a formatted float parses as a decimal")
}

/// `Database\Factories\CategoryCorrectionFactory`.
#[factory(CategoryCorrection)]
pub struct CategoryCorrectionFactory;

impl CategoryCorrectionFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<CategoryCorrection> {
        create!(CategoryCorrection {
            user: User::factory(),
            transaction: Transaction::factory(),
            source: CategorySource::Ai,
            confidence: fake_confidence(fake, 0.0),
        })
    }
}
