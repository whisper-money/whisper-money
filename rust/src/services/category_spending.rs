//! `App\Services\CategorySpendingService` (`comparedExpense`, `topLevelExpense`, `uncategorizedExpenseCount`,
//! `hasEstimates`), the `CategoryTree::rollUp` it ranks with, and the dashboard API's monthly
//! spending: where the money went, by category.
//!
//! `forPeriod` ranks the public API's spending by category.

use std::collections::{BTreeMap, HashMap};

use laravel::db::{self, AssertSqlSafe, Condition, FromRow, col};
use laravel::str::Uuid;
use serde_json::{Value, json};

use crate::enums::CategoryType;
use crate::http::middleware::current_language;
use crate::locale::Translations;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, Transaction, User};
use crate::services::cashflow_aggregate::{self, CashflowAggregate};
use crate::services::period::Period;
use crate::support::ownership_share::OWNED_AMOUNT_SQL;

/// How many categories [`compared_expense`] ranks.
const TOP_CATEGORIES: usize = 10;

/// A row of the rolled-up tree: a category with what was spent on it and under it.
pub struct Node {
    pub category_id: Option<Uuid>,
    pub category: Value,
    pub amount: i64,
    pub has_children: bool,
    pub is_direct: bool,
}

/// What [`compared_expense`] gives: the ranked rows, the uncategorized spending and the total.
pub struct ComparedExpense {
    pub categories: Vec<Value>,
    pub uncategorized: i64,
    pub total: i64,
}

/// A period's expense side as the cashflow card adds it up (user's currency, owner's share,
/// archived activity left out, refunds netted, onboarding estimates left out), ranked by category
/// up the tree and compared with the period before (`comparedExpense`). Drilling into a parent
/// ranks its children, `total` is what its subtree spent and `uncategorized` is 0.
///
/// # Errors
///
/// Fails when the rows, the categories or the rates can't be read.
pub async fn compared_expense(
    user: &User,
    period: Period,
    drill_parent_id: Option<Uuid>,
) -> laravel::Result<ComparedExpense> {
    let previous_period = period.previous();
    let window = measured_window(user, previous_period, period);
    let compared = cashflow_aggregate::compared(window, &user.currency_code, period, previous_period).await?;

    let current: Vec<&CashflowAggregate> = compared
        .current
        .iter()
        .filter(|aggregate| aggregate.is_expense_side())
        .collect();
    let previous_side = compared.previous.iter().filter(|aggregate| aggregate.is_expense_side());
    let tree = CategoryTree::of(user.id).await?;
    let mut categories = tree.spent(&per_category(current.iter().copied()), drill_parent_id);
    let previous = tree.spent(&per_category(previous_side), drill_parent_id);

    let (uncategorized, total) = match drill_parent_id {
        None => (
            -CashflowAggregate::total(
                current
                    .iter()
                    .copied()
                    .filter(|aggregate| aggregate.category_id.is_none()),
            ),
            -CashflowAggregate::total(current.iter().copied()),
        ),
        Some(_) => (0, categories.iter().map(|node| node.amount).sum()),
    };

    categories.sort_by_key(|node| std::cmp::Reverse(node.amount));
    let categories = categories
        .into_iter()
        .take(TOP_CATEGORIES)
        .map(|node| {
            let previous_amount = previous
                .iter()
                .find(|earlier| earlier.category_id == node.category_id)
                .map_or(0, |earlier| earlier.amount);
            json!({
                "category": node.category,
                "category_id": node.category_id,
                "amount": node.amount,
                "previous_amount": previous_amount,
                "total_amount": total,
                "has_children": node.has_children,
                "is_direct": node.is_direct,
            })
        })
        .collect();

    Ok(ComparedExpense {
        categories,
        uncategorized,
        total,
    })
}

/// What [`top_level_expense`] gives, each figure by the position of its period.
pub struct TopLevelExpense {
    /// The top-level categories with a movement in any period, by id. Refunds are netted, so an
    /// amount can be negative.
    pub categories: BTreeMap<Uuid, Vec<i64>>,
    /// What no category claims yet.
    pub uncategorized: Vec<i64>,
}

/// What each top-level category spent in several periods, by the rules of [`compared_expense`]
/// (`topLevelExpense`). The periods must not overlap and go from the oldest to the newest.
///
/// # Errors
///
/// Fails when the rows, the categories or the rates can't be read.
pub async fn top_level_expense(user: &User, periods: &[Period]) -> laravel::Result<TopLevelExpense> {
    let mut expense = TopLevelExpense {
        categories: BTreeMap::new(),
        uncategorized: vec![0; periods.len()],
    };
    let (Some(oldest), Some(newest)) = (periods.first(), periods.last()) else {
        return Ok(expense);
    };
    let window = measured_window(user, *oldest, *newest);
    let by_period = cashflow_aggregate::by_period(window, &user.currency_code, periods).await?;
    let tree = CategoryTree::of(user.id).await?;

    for (position, aggregates) in by_period.iter().enumerate() {
        for aggregate in aggregates.iter().filter(|aggregate| aggregate.is_expense_side()) {
            let Some(category_id) = aggregate.category_id else {
                expense.uncategorized[position] -= aggregate.amount;
                continue;
            };
            let root = tree.root_of(category_id);
            // A category under a deleted one is on no dashboard list.
            if tree.get(root).is_some() {
                expense.categories.entry(root).or_insert_with(|| vec![0; periods.len()])[position] -= aggregate.amount;
            }
        }
    }

    Ok(expense)
}

/// The user's movements from one period's start to another's end, onboarding estimates left out.
fn measured_window(user: &User, oldest: Period, newest: Period) -> Condition {
    Transaction::user_id.eq(user.id)
        & Transaction::without_estimates()
        & Transaction::transaction_date.between(oldest.transaction_days().0, newest.transaction_days().1)
}

/// Expense spending per category over the period, rolled up the tree and kept where it is positive
/// (`forPeriod`): ownership weighted, archived activity left out, unconverted, onboarding
/// estimates counted. Drilling into a parent ranks its children.
///
/// # Errors
///
/// Fails when the rows or the categories can't be read.
pub async fn for_period(user_id: Uuid, period: Period, drill_parent_id: Option<Uuid>) -> laravel::Result<Vec<Node>> {
    #[derive(FromRow)]
    struct Spent {
        category_id: Uuid,
        total_amount: i64,
    }

    let spent = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .join(
            "categories",
            col("transactions.category_id").eq(col("categories.id"))
                & col("categories.type").eq(CategoryType::Expense)
                & col("categories.deleted_at").is_null(),
        )
        .filter(
            Transaction::user_id.eq(user_id)
                & Transaction::not_deleted()
                & period.transactions()
                & Transaction::without_archived_account_activity(),
        )
        .select((
            "transactions.category_id",
            db::raw!(AssertSqlSafe(format!("cast(sum({OWNED_AMOUNT_SQL}) as signed)"))).alias("total_amount"),
        ))
        .group_by(["transactions.category_id"])
        .get::<Spent>()
        .await?;
    let per_category: Vec<(Uuid, i64)> = spent.iter().map(|row| (row.category_id, -row.total_amount)).collect();

    Ok(CategoryTree::of(user_id).await?.spent(&per_category, drill_parent_id))
}

/// How many movements make up [`compared_expense`]'s `uncategorized` figure: outflows with no
/// category, counted by the same rules (`uncategorizedExpenseCount`).
///
/// # Errors
///
/// Fails when the rows can't be counted.
pub async fn uncategorized_expense_count(user: &User, period: Period) -> laravel::Result<u64> {
    db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & Transaction::without_estimates()
                & period.transactions()
                & Transaction::without_archived_account_activity()
                & Transaction::category_id.is_null()
                & Transaction::amount.lt(0),
        )
        .count()
        .await
}

/// Whether the period holds onboarding estimates, which [`compared_expense`] leaves out and the
/// cashflow card counts (`hasEstimates`).
///
/// # Errors
///
/// Fails when the rows can't be read.
pub async fn has_estimates(user: &User, period: Period) -> laravel::Result<bool> {
    Transaction::query()
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & period.transactions()
                & Transaction::estimates(),
        )
        .exists()
        .await
}

/// What was spent on expense categories over `from..=to`, at the owner's share, without archived
/// activity, refunds netted and never below 0 (`DashboardAnalyticsController::calculateSpending`).
///
/// # Errors
///
/// Fails when the rows can't be read.
pub async fn expense_total(user: &User, period: Period) -> laravel::Result<i64> {
    let sum: Option<i64> = db::table("transactions")
        .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
        .join("categories", col("categories.id").eq(col("transactions.category_id")))
        .filter(
            Transaction::user_id.eq(user.id)
                & Transaction::not_deleted()
                & period.transactions()
                & Transaction::without_archived_account_activity()
                & col("categories.type").eq(CategoryType::Expense)
                & col("categories.deleted_at").is_null(),
        )
        .value(db::raw!(AssertSqlSafe(format!(
            "cast(sum({OWNED_AMOUNT_SQL}) as signed)"
        ))))
        .await?;

    Ok((-sum.unwrap_or(0)).max(0))
}

/// The categorized groups' amounts by category, in the order the groups come (`perCategory`).
fn per_category<'a>(aggregates: impl IntoIterator<Item = &'a CashflowAggregate>) -> Vec<(Uuid, i64)> {
    let mut spent: Vec<(Uuid, i64)> = Vec::new();
    for aggregate in aggregates {
        let Some(id) = aggregate.category_id else {
            continue;
        };
        match spent.iter_mut().find(|(category_id, _)| *category_id == id) {
            Some((_, amount)) => *amount -= aggregate.amount,
            None => spent.push((id, -aggregate.amount)),
        }
    }

    spent
}

/// The user's live categories, by id, for rolling spending up the tree (`CategoryTree`).
pub struct CategoryTree {
    categories: HashMap<Uuid, Category>,
    child_counts: HashMap<Uuid, usize>,
}

/// How a category shows in a [`BreakdownRow`]: the category itself, or a copy renamed "Direct"
/// carrying what sits on a parent itself.
pub struct Shown {
    pub id: Uuid,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

impl Shown {
    fn of(category: &Category) -> Self {
        Self {
            id: category.id,
            name: category.name.clone(),
            color: category.color.clone(),
            icon: category.icon.clone(),
        }
    }

    fn renamed(&self, name: &str) -> Self {
        Self {
            id: self.id,
            name: name.to_owned(),
            color: self.color.clone(),
            icon: self.icon.clone(),
        }
    }
}

/// A row of [`CategoryTree::spending_breakdown`], with the level below nested beneath it.
pub struct BreakdownRow {
    pub category: Shown,
    pub amount: i64,
    pub children: Vec<(Shown, i64)>,
}

impl CategoryTree {
    /// The user's live categories.
    ///
    /// # Errors
    ///
    /// Fails when the categories can't be read.
    pub async fn of(user_id: Uuid) -> laravel::Result<Self> {
        let categories: HashMap<Uuid, Category> = Category::query()
            .filter(Category::user_id.eq(user_id) & Category::not_deleted())
            .get()
            .await?
            .into_iter()
            .map(|category| (category.id, category))
            .collect();
        let mut child_counts = HashMap::new();
        for parent_id in categories.values().filter_map(|category| category.parent_id) {
            *child_counts.entry(parent_id).or_insert(0) += 1;
        }

        Ok(Self {
            categories,
            child_counts,
        })
    }

    /// The live category with this id.
    #[must_use]
    pub fn get(&self, id: Uuid) -> Option<&Category> {
        self.categories.get(&id)
    }

    /// Every live category's id.
    pub fn ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.categories.keys().copied()
    }

    /// The live categories right under `parent`.
    pub fn children_of(&self, parent: Uuid) -> impl Iterator<Item = &Category> + '_ {
        self.categories
            .values()
            .filter(move |category| category.parent_id == Some(parent))
    }

    /// Where `category_id` sits under `root`: `Some(None)` for `root` itself, the child of `root`
    /// whose subtree holds it, or `None` outside that subtree. The walk up stops at a deleted
    /// ancestor and at the tree's depth.
    #[must_use]
    pub fn child_under(&self, category_id: Uuid, root: Uuid) -> Option<Option<Uuid>> {
        let chain = self.chain_from_root(category_id);
        let index = chain.iter().position(|id| *id == root)?;

        Some(chain.get(index + 1).copied())
    }

    /// The top of the chain above `category_id`: itself for a top-level category, else its
    /// furthest ancestor, a deleted one ending the walk (`end(ancestorAndSelfIds())`).
    #[must_use]
    pub fn root_of(&self, category_id: Uuid) -> Uuid {
        self.chain_from_root(category_id)[0]
    }

    /// A two-level breakdown (`spendingBreakdown`): each top-level category with its rolled-up
    /// amount and the sub-categories under it, grand-children folded into their level-two
    /// ancestor, and what sits on a parent split across children as a "Direct" child. Drilled into
    /// a parent, its children are the rows and its own amount a "Direct" row; categories outside
    /// it drop out. Rows come in the order their first amounts do, children richest first.
    #[must_use]
    pub fn spending_breakdown(&self, per_category: &[(Uuid, i64)], drill_parent_id: Option<Uuid>) -> Vec<BreakdownRow> {
        struct Root {
            key: (Uuid, bool),
            row: BreakdownRow,
            direct: i64,
        }

        let direct_name = Translations::of(&current_language()).get("Direct");
        let mut roots: Vec<Root> = Vec::new();
        for &(category_id, amount) in per_category {
            if !self.categories.contains_key(&category_id) {
                continue;
            }
            let Some((row_id, is_direct)) = self.display_node_for(category_id, drill_parent_id) else {
                continue;
            };
            // A root whose category was deleted under a live child has nothing to show (PHP fails).
            let Some(category) = self.categories.get(&row_id) else {
                continue;
            };

            let position = match roots.iter().position(|root| root.key == (row_id, is_direct)) {
                Some(position) => position,
                None => {
                    let shown = Shown::of(category);
                    roots.push(Root {
                        key: (row_id, is_direct),
                        row: BreakdownRow {
                            category: if is_direct { shown.renamed(&direct_name) } else { shown },
                            amount: 0,
                            children: Vec::new(),
                        },
                        direct: 0,
                    });
                    roots.len() - 1
                }
            };
            let root = &mut roots[position];
            root.row.amount += amount;

            let chain = self.chain_from_root(category_id);
            let below = match drill_parent_id {
                None => chain.get(1),
                Some(parent) => chain
                    .iter()
                    .position(|id| *id == parent)
                    .and_then(|index| chain.get(index + 2)),
            };
            let Some(&child_id) = below.filter(|_| !is_direct) else {
                root.direct += amount;
                continue;
            };
            match root.row.children.iter_mut().find(|(child, _)| child.id == child_id) {
                Some((_, total)) => *total += amount,
                None => {
                    if let Some(child) = self.categories.get(&child_id) {
                        root.row.children.push((Shown::of(child), amount));
                    }
                }
            }
        }

        roots
            .into_iter()
            .map(|mut root| {
                if root.direct != 0 && !root.row.children.is_empty() {
                    let direct = root.row.category.renamed(&direct_name);
                    root.row.children.push((direct, root.direct));
                }
                root.row.children.sort_by_key(|(_, amount)| std::cmp::Reverse(*amount));
                root.row
            })
            .collect()
    }

    /// The rolled-up rows that spent something (`spentCategories`): a top spending list has no
    /// place for a category refunds net below zero.
    fn spent(&self, per_category: &[(Uuid, i64)], drill_parent_id: Option<Uuid>) -> Vec<Node> {
        let mut nodes = self.roll_up(per_category, drill_parent_id);
        nodes.retain(|node| node.amount > 0);

        nodes
    }

    /// `rollUp`: undrilled, child spending folds into its root ancestor; drilled into a parent, its
    /// children become the rows, plus a "Parent" node for what sits on the parent itself.
    #[must_use]
    pub fn roll_up(&self, per_category: &[(Uuid, i64)], drill_parent_id: Option<Uuid>) -> Vec<Node> {
        let mut nodes: Vec<(String, Node)> = Vec::new();
        let mut add = |key: String, amount: i64, node: &dyn Fn() -> Node| match nodes
            .iter_mut()
            .find(|(existing, _)| *existing == key)
        {
            Some((_, existing)) => existing.amount += amount,
            None => {
                let mut node = node();
                node.amount = amount;
                nodes.push((key, node));
            }
        };

        for &(category_id, amount) in per_category {
            if !self.categories.contains_key(&category_id) {
                if drill_parent_id.is_none() {
                    add("uncategorized".to_owned(), amount, &|| Node {
                        category_id: None,
                        category: Value::Null,
                        amount: 0,
                        has_children: false,
                        is_direct: false,
                    });
                }
                continue;
            }

            let Some((target_id, is_direct)) = self.display_node_for(category_id, drill_parent_id) else {
                continue;
            };
            let Some(display) = self.categories.get(&target_id) else {
                continue;
            };

            if is_direct {
                add(format!("{target_id}:direct"), amount, &|| Node {
                    category_id: Some(display.id),
                    category: direct_node(display),
                    amount: 0,
                    has_children: false,
                    is_direct: true,
                });
                continue;
            }

            add(target_id.to_string(), amount, &|| Node {
                category_id: Some(display.id),
                category: serde_json::to_value(display).unwrap_or(Value::Null),
                amount: 0,
                has_children: self.child_counts.get(&display.id).copied().unwrap_or(0) > 0,
                is_direct: false,
            });
        }

        nodes.into_iter().map(|(_, node)| node).collect()
    }

    /// Which node a category's amount goes to, and whether it is the drilled parent's own
    /// (`displayNodeFor`). `None` when the category is outside the drilled subtree.
    fn display_node_for(&self, category_id: Uuid, drill_parent_id: Option<Uuid>) -> Option<(Uuid, bool)> {
        let chain = self.chain_from_root(category_id);
        let offset = match drill_parent_id {
            None => 0,
            Some(parent) => chain.iter().position(|id| *id == parent)? + 1,
        };

        match chain.get(offset) {
            Some(id) => Some((*id, false)),
            None => drill_parent_id.map(|parent| (parent, true)),
        }
    }

    /// The ids from the top-level ancestor down to the category, guarded against cycles.
    fn chain_from_root(&self, category_id: Uuid) -> Vec<Uuid> {
        let mut chain = Vec::new();
        let mut current = Some(category_id);
        while let Some(id) = current {
            if chain.len() > Category::MAX_DEPTH {
                break;
            }
            chain.insert(0, id);
            current = self.categories.get(&id).and_then(|category| category.parent_id);
        }

        chain
    }
}

/// The synthetic node carrying a drilled parent's own spending, named "Parent".
fn direct_node(category: &Category) -> Value {
    json!({
        "id": category.id,
        "name": Translations::of(&current_language()).get("Parent"),
        "icon": category.icon,
        "color": category.color,
        "type": category.r#type,
        "cashflow_direction": category.cashflow_direction,
        "parent_id": category.parent_id,
    })
}
