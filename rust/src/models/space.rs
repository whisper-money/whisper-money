use laravel::model::{BelongsTo, BelongsToMany, Faker, HasMany, IntoCreate, create, factory, join_row, joined, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::concerns::SoftDeletes;
use crate::models::{
    Account, AutomationRule, BankingConnection, Budget, Category, Label, SavedFilter, SpaceInvitation, Transaction,
    User, model_date,
};

/// The role `Space::role_for` gives the user who owns the space; members hold their `space_user` one.
pub const OWNER_ROLE: &str = "owner";

/// A row of `spaces`: the tenant every financial record belongs to. Each user owns one personal
/// space, created with the user, and may own or be invited into shared ones.
#[model]
pub struct Space {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub name: String,
    #[default]
    pub personal: bool,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(foreign_key = "owner_id")]
    pub owner: BelongsTo<User>,
    /// The users invited into the space. The owner isn't one of them: ownership is implicit.
    #[belongs_to_many]
    pub members: BelongsToMany<User, SpaceMembership>,
    #[has_many]
    pub invitations: HasMany<SpaceInvitation>,
    #[has_many(filter = Account::not_deleted())]
    pub accounts: HasMany<Account>,
    #[has_many(filter = BankingConnection::not_deleted())]
    pub banking_connections: HasMany<BankingConnection>,
    #[has_many(filter = Transaction::not_deleted())]
    pub transactions: HasMany<Transaction>,
    #[has_many(filter = Category::not_deleted())]
    pub categories: HasMany<Category>,
    #[has_many(filter = Label::not_deleted())]
    pub labels: HasMany<Label>,
    #[has_many(filter = AutomationRule::not_deleted())]
    pub automation_rules: HasMany<AutomationRule>,
    #[has_many]
    pub saved_filters: HasMany<SavedFilter>,
    #[has_many(filter = Budget::not_deleted())]
    pub budgets: HasMany<Budget>,
}

/// A row of `space_user`, the membership of an invited user.
#[join_row(table = "space_user")]
pub struct SpaceMembership {
    pub id: Uuid,
    #[default]
    pub role: String,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
}

impl Space {
    /// Whether the user owns the space or is a member of it. The owner check needs no query, which
    /// covers the personal space.
    pub async fn has_member(&self, user: &User) -> laravel::Result<bool> {
        if self.owner_id == user.id {
            return Ok(true);
        }

        self.members().query().filter(User::id.eq(user.id)).exists().await
    }

    /// The user's role in the space: [`OWNER_ROLE`], their membership's role, or `None` when they
    /// have no access.
    pub async fn role_for(&self, user: &User) -> laravel::Result<Option<String>> {
        if self.owner_id == user.id {
            return Ok(Some(OWNER_ROLE.to_owned()));
        }

        Ok(self
            .members()
            .joined()
            .find(user.id)
            .await?
            .map(|member| member.join.role))
    }

    /// Makes the user a member of the space with `role`. `space_user` keys its rows by a UUID the
    /// database doesn't generate, so the membership is written here rather than by a bare `attach`.
    pub async fn add_member(&self, user: &User, role: &str) -> laravel::Result<()> {
        let now = laravel::now().timestamp();

        self.members()
            .attach((
                user,
                joined!(SpaceMembership {
                    id: laravel::str::uuid7(),
                    role,
                    created_at: now,
                    updated_at: now,
                }),
            ))
            .await?;

        Ok(())
    }
}

/// `Database\Factories\SpaceFactory`.
#[factory(Space)]
pub struct SpaceFactory;

impl SpaceFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Space> {
        create!(Space {
            owner: User::factory(),
            name: fake.company(),
            personal: false,
        })
    }

    #[must_use]
    pub fn personal(self) -> Self {
        self.state(|space, _| space.personal(true).name("Personal"))
    }
}
