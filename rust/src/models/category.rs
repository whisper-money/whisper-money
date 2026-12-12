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

    /// The live categories under this one, at any depth: `CategoryTree::descendantIds`.
    pub async fn descendant_ids(&self) -> laravel::Result<Vec<Uuid>> {
        let mut descendants = Self::expand(self.user_id, &[self.id]).await?;
        descendants.retain(|id| *id != self.id);

        Ok(descendants)
    }

    /// The given categories and every live one under them, at any depth: `CategoryTree::expand`,
    /// which picking a category to filter by widens the selection to.
    pub async fn expand(user_id: Uuid, ids: &[Uuid]) -> laravel::Result<Vec<Uuid>> {
        let mut collected: Vec<Uuid> = Vec::new();
        for id in ids {
            if !collected.contains(id) {
                collected.push(*id);
            }
        }
        let mut frontier = collected.clone();

        for _ in 1..Self::MAX_DEPTH {
            if frontier.is_empty() {
                break;
            }
            let children: Vec<Uuid> = Self::query()
                .filter(Self::user_id.eq(user_id) & Self::parent_id.is_in(frontier) & Self::not_deleted())
                .pluck(Self::id)
                .await?
                .into_iter()
                .filter(|id| !collected.contains(id))
                .collect();

            collected.extend(&children);
            frontier = children;
        }

        Ok(collected)
    }

    /// How deep the category sits, a root being level 1. A deleted ancestor ends the walk, as it
    /// does in `CategoryTree::depth`.
    pub async fn depth(&self) -> laravel::Result<usize> {
        let mut depth = 1;
        let mut parent_id = self.parent_id;

        while let Some(id) = parent_id
            && depth <= Self::MAX_DEPTH
        {
            parent_id = Self::query()
                .filter(Self::user_id.eq(self.user_id) & Self::id.eq(id) & Self::not_deleted())
                .value(Self::parent_id)
                .await?
                .flatten();
            depth += 1;
        }

        Ok(depth)
    }

    /// How many levels the category's subtree holds, itself included (a leaf is 1):
    /// `CategoryTree::subtreeDepth`.
    pub async fn subtree_depth(&self) -> laravel::Result<usize> {
        let mut depth = 1;
        let mut frontier = vec![self.id];

        for _ in 1..Self::MAX_DEPTH {
            let children = self.children_of(&frontier).await?;
            if children.is_empty() {
                break;
            }

            depth += 1;
            frontier = children;
        }

        Ok(depth)
    }

    /// Whether nesting the category under `parent_id` would put it under itself or one of its own
    /// descendants.
    pub async fn would_create_cycle(&self, parent_id: Uuid) -> laravel::Result<bool> {
        Ok(parent_id == self.id || self.descendant_ids().await?.contains(&parent_id))
    }

    /// What, if anything, keeps this category from becoming the parent of `moving` (a new
    /// category when `None`): a cycle, or a subtree deeper than [`Self::MAX_DEPTH`].
    pub async fn misplacement(&self, moving: Option<&Category>) -> laravel::Result<Option<Misplacement>> {
        if let Some(moving) = moving
            && moving.would_create_cycle(self.id).await?
        {
            return Ok(Some(Misplacement::Cycle));
        }

        let subtree_depth = match moving {
            Some(moving) => moving.subtree_depth().await?,
            None => 1,
        };

        Ok((self.depth().await? + subtree_depth > Self::MAX_DEPTH).then_some(Misplacement::TooDeep))
    }

    /// Gives every descendant the category's type and cashflow direction, so a subtree stays on
    /// one type: `CategoryTree::syncDescendantTypes`.
    pub async fn sync_descendant_types(&self) -> laravel::Result<()> {
        let descendants = self.descendant_ids().await?;
        if descendants.is_empty() {
            return Ok(());
        }

        Self::query()
            .filter(Self::user_id.eq(self.user_id) & Self::id.is_in(descendants))
            .update()
            .r#type(self.r#type)
            .cashflow_direction(self.cashflow_direction)
            .await?;

        Ok(())
    }

    /// Moves the category's children under `parent_id` (the root level when `None`), then deletes
    /// the category on its own: `CategoryTree::detachChildrenAndDelete`.
    ///
    /// # Errors
    ///
    /// Fails with a unique violation when a moved child's name is taken at its new level.
    pub async fn detach_children_and_delete(&self, parent_id: Option<Uuid>) -> laravel::Result<()> {
        Self::query()
            .filter(Self::parent_id.eq(self.id) & Self::not_deleted())
            .update()
            .parent_id(parent_id)
            .await?;

        self.delete_subtree().await
    }

    /// Soft-deletes the category and its whole subtree, and uncategorizes the transactions that
    /// were in any of them: `CategoryTree::deleteSubtree`.
    pub async fn delete_subtree(&self) -> laravel::Result<()> {
        let mut ids = vec![self.id];
        ids.extend(self.descendant_ids().await?);

        Transaction::query()
            .filter(
                Transaction::user_id.eq(self.user_id)
                    & Transaction::category_id.is_in(ids.clone())
                    & Transaction::not_deleted(),
            )
            .update()
            .category_id(None::<Uuid>)
            .await?;

        Self::query()
            .filter(Self::user_id.eq(self.user_id) & Self::id.is_in(ids) & Self::not_deleted())
            .update()
            .deleted_at(laravel::now().timestamp())
            .await?;

        Ok(())
    }

    async fn children_of(&self, parent_ids: &[Uuid]) -> laravel::Result<Vec<Uuid>> {
        Self::query()
            .filter(Self::user_id.eq(self.user_id) & Self::parent_id.is_in(parent_ids.to_vec()) & Self::not_deleted())
            .pluck(Self::id)
            .await
    }
}

// @parity policy:App\Policies\CategoryPolicy
concerns::handles_user_ownership!(CategoryPolicy for Category);

/// Why a category can't go under a parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Misplacement {
    /// The parent is the category itself or one of its descendants.
    Cycle,
    /// The moved subtree would end up more than [`Category::MAX_DEPTH`] levels deep.
    TooDeep,
}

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
