//! The `categories` table: `App\Models\Category`.

use laravel::model::{BelongsTo, Draft, Faker, HasMany, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::{CategoryCashflowDirection, CategoryType};
use crate::models::concerns::{self, BelongsToSpace, SoftDeletes};
use crate::models::{Space, Transaction, User};

/// A row of `categories`: a node of the user's category tree, at most [`Category::MAX_DEPTH`]
/// levels deep.
///
/// It serializes as every category selector receives it: `id`, `name`, `icon`, `color`, `type`,
/// `cashflow_direction` and `parent_id`, then the loaded relations. The generated
/// `active_unique_marker` and `parent_unique_marker` columns are left out of the model, so writes
/// never set them.
///
/// The PHP model soft-deletes: a query must add [`SoftDeletes::not_deleted`] itself.
#[model(hooks, table = "categories")]
pub struct Category {
    pub id: Uuid,
    pub name: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub r#type: CategoryType,
    #[default]
    pub cashflow_direction: CategoryCashflowDirection,
    #[serde(skip)]
    pub user_id: Uuid,
    pub parent_id: Option<Uuid>,
    #[serde(skip)]
    pub created_at: Option<Timestamp>,
    #[serde(skip)]
    pub updated_at: Option<Timestamp>,
    #[serde(skip)]
    pub deleted_at: Option<Timestamp>,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    #[serde(skip)]
    pub import_id: Option<Uuid>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    #[belongs_to(foreign_key = "parent_id", filter = Category::not_deleted())]
    pub parent: BelongsTo<Option<Category>>,
    #[has_many(foreign_key = "parent_id", filter = Category::not_deleted())]
    pub children: HasMany<Category>,
    #[has_many(filter = Transaction::not_deleted())]
    pub transactions: HasMany<Transaction>,
}

impl Hooks for Category {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for Category {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl SoftDeletes for Category {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl Category {
    /// The deepest a category can nest; a root counts as level 1.
    pub const MAX_DEPTH: usize = 3;

    #[must_use]
    pub const fn is_root(&self) -> bool {
        self.parent_id.is_none()
    }
}

// @parity policy:App\Policies\CategoryPolicy
concerns::handles_user_ownership!(CategoryPolicy for Category);

/// `Database\Factories\CategoryFactory`. The name carries a unique number so it never matches one
/// a test gives by hand for the same user, which the active-name unique index would reject.
#[factory(Category)]
pub struct CategoryFactory;

const NAMES: [&str; 20] = [
    "Food",
    "Transport",
    "Entertainment",
    "Shopping",
    "Healthcare",
    "Utilities",
    "Travel",
    "Education",
    "Bills",
    "Investments",
    "Savings",
    "Insurance",
    "Gifts",
    "Personal Care",
    "Sports",
    "Hobbies",
    "Subscriptions",
    "Dining",
    "Groceries",
    "Clothing",
];

const ICONS: [&str; 39] = [
    "AlertCircle",
    "AlertTriangle",
    "ArrowDownCircle",
    "ArrowLeftRight",
    "ArrowUpCircle",
    "Baby",
    "Banknote",
    "Briefcase",
    "Building",
    "Building2",
    "Car",
    "Clock",
    "CreditCard",
    "Dices",
    "FileText",
    "Gift",
    "GraduationCap",
    "HandHeart",
    "Heart",
    "HelpCircle",
    "Home",
    "Landmark",
    "Mail",
    "PiggyBank",
    "Plane",
    "Receipt",
    "ReceiptText",
    "Repeat",
    "RotateCcw",
    "Scale",
    "Shield",
    "ShieldCheck",
    "ShoppingBag",
    "TrendingUp",
    "Undo2",
    "Users",
    "Users2",
    "Utensils",
    "Wallet",
];

/// The colors categories and labels pick from.
pub(crate) const COLORS: [&str; 14] = [
    "amber", "blue", "cyan", "emerald", "gray", "green", "indigo", "orange", "pink", "purple", "red", "slate", "teal",
    "yellow",
];

impl CategoryFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Category> {
        let name = format!("{} {}", fake.pick(&NAMES), fake.unique().number(1..=999_999_u32));

        create!(Category {
            name,
            icon: *fake.pick(&ICONS),
            color: *fake.pick(&COLORS),
            r#type: *fake.pick(&CategoryType::ALL),
            cashflow_direction: CategoryCashflowDirection::Hidden,
            user: User::factory(),
        })
    }

    /// Nests the category under `parent`, inheriting its owner, type and cashflow direction.
    #[must_use]
    pub fn child_of(self, parent: &Category) -> Self {
        let (parent_id, user_id, kind, direction) =
            (parent.id, parent.user_id, parent.r#type, parent.cashflow_direction);

        self.state(move |category, _| {
            category
                .parent_id(parent_id)
                .user_id(user_id)
                .r#type(kind)
                .cashflow_direction(direction)
        })
    }
}
