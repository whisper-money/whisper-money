use laravel::db::Condition;
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Account, User};

/// A row of `banks`: a public bank (no `user_id`) or one a user added for themselves.
///
/// The PHP model soft-deletes: a query must add [`Bank::not_deleted`] itself.
#[model]
pub struct Bank {
    pub id: Uuid,
    pub user_id: Option<Uuid>,
    pub name: String,
    pub logo: Option<String>,
    #[serde(skip)]
    pub created_at: Option<Timestamp>,
    #[serde(skip)]
    pub updated_at: Option<Timestamp>,
    #[serde(skip)]
    pub deleted_at: Option<Timestamp>,
    #[serde(skip)]
    pub import_id: Option<Uuid>,

    #[belongs_to]
    pub user: BelongsTo<Option<User>>,
    #[has_many]
    pub accounts: HasMany<Account>,
}

impl Bank {
    /// The scope the PHP model's `SoftDeletes` applies to every query.
    #[must_use]
    pub fn not_deleted() -> Condition {
        Self::deleted_at.is_null()
    }

    /// The public banks plus the user's own: `scopeAvailableForUser`.
    #[must_use]
    pub fn available_for(user: &User) -> Condition {
        Self::user_id.is_null() | Self::user_id.eq(user.id)
    }
}

/// `Database\Factories\BankFactory`.
#[factory(Bank)]
pub struct BankFactory;

impl BankFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Bank> {
        create!(Bank { name: fake.company() })
    }
}
