//! Categories: `CreateDefaultCategories`, the category tree and the name's unique index, ported
//! from the in-process tests of `tests/Feature/Settings/CategoryTest.php` and
//! `CategoryTreeTest.php`. Their HTTP tests run against this app as they are.

use std::collections::HashMap;

use app::actions::default_categories::{create_default_categories, default_categories};
use app::enums::{CategoryCashflowDirection, CategoryType};
use app::models::concerns::SoftDeletes;
use app::models::{Category, User};
use laravel::db;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::support::QueryLog;

async fn categories_of(user: &User) -> laravel::Result<HashMap<String, Category>> {
    let categories = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .get()
        .await?;

    Ok(categories
        .into_iter()
        .map(|category| (category.name.clone(), category))
        .collect())
}

#[laravel::test]
async fn default_categories_are_created_when_user_registers(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;

    create_default_categories(&mut user, "en").await?;

    let categories = categories_of(&user).await?;
    assert_eq!(categories.len(), 65);
    for name in ["Food", "Transportation", "Salary", "Insurance"] {
        assert!(categories.contains_key(name), "{name} is missing");
    }
    for (name, kind, direction) in [
        (
            "Investments",
            CategoryType::Investment,
            CategoryCashflowDirection::Outflow,
        ),
        ("Savings", CategoryType::Savings, CategoryCashflowDirection::Outflow),
        (
            "Other investments",
            CategoryType::Investment,
            CategoryCashflowDirection::Outflow,
        ),
        (
            "From account of relatives",
            CategoryType::Transfer,
            CategoryCashflowDirection::Inflow,
        ),
        ("Food", CategoryType::Expense, CategoryCashflowDirection::Hidden),
    ] {
        assert_eq!(
            (categories[name].r#type, categories[name].cashflow_direction),
            (kind, direction),
            "{name}"
        );
    }
    assert!(
        categories
            .values()
            .all(|category| category.space_id == user.current_space_id)
    );

    Ok(())
}

#[laravel::test]
async fn default_categories_nest_children_under_their_configured_parent(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;

    create_default_categories(&mut user, "en").await?;

    let categories = categories_of(&user).await?;
    let id = |name: &str| Some(categories[name].id);
    for root in ["Food", "Housing", "Salary"] {
        assert_eq!(categories[root].parent_id, None, "{root}");
    }
    for (child, parent) in [
        ("Groceries", "Food"),
        ("Electricity", "Utility services"),
        ("Rent and maintenance", "Housing"),
        ("Mortgage", "Housing"),
        ("Fuel", "Transportation"),
        ("Other investments", "Investments"),
    ] {
        assert_eq!(categories[child].parent_id, id(parent), "{child}");
    }

    Ok(())
}

#[laravel::test]
async fn default_child_categories_attach_to_an_already_existing_parent(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    let food = Category::factory()
        .state(|category, _| category.name("Food").r#type(CategoryType::Expense))
        .for_(Category::user, &user)
        .create()
        .await?;

    create_default_categories(&mut user, "en").await?;

    assert_eq!(categories_of(&user).await?["Groceries"].parent_id, Some(food.id));

    Ok(())
}

#[laravel::test]
async fn default_categories_are_not_created_twice_for_the_same_user(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;

    create_default_categories(&mut user, "en").await?;
    create_default_categories(&mut user, "en").await?;

    assert_eq!(categories_of(&user).await?.len(), 65);

    Ok(())
}

#[laravel::test]
async fn default_categories_follow_the_users_language(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().state(|user, _| user.locale("es")).create().await?;

    create_default_categories(&mut user, "en").await?;

    let categories = categories_of(&user).await?;
    assert_eq!(categories.len(), default_categories("es").len());
    assert_eq!(
        categories["Supermercado"].parent_id,
        Some(categories["Alimentación"].id)
    );

    Ok(())
}

#[laravel::test]
async fn signing_up_creates_the_default_categories(app: Application) -> laravel::Result<()> {
    app.post("/register")
        .form([
            ("name", "Test User"),
            ("email", "test@example.com"),
            ("password", "password"),
            ("password_confirmation", "password"),
        ])
        .await
        .assert_redirect();

    let user = User::first_where(User::email.eq("test@example.com"))
        .await?
        .expect("the user signed up");
    assert_eq!(categories_of(&user).await?.len(), 65);

    Ok(())
}

#[laravel::test]
async fn category_names_are_unique_per_user(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = |color: &'static str| {
        create!(Category {
            name: "Test Category",
            icon: "Tag",
            color: color,
            r#type: CategoryType::Expense,
            user_id: user.id,
        })
    };

    category("red").await?;
    let duplicate = category("blue").await;

    // The settings handler tells a duplicate name from other violations by the index's name...
    assert!(duplicate.is_err_and(|error| {
        db::is_unique_violation(&error)
            && error
                .to_string()
                .contains("categories_user_id_parent_name_active_unique")
    }));

    Ok(())
}

#[laravel::test]
async fn factory_categories_never_take_a_name_the_user_already_has(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    Category::factory()
        .state(|category, _| category.name("Insurance"))
        .for_(Category::user, &user)
        .create()
        .await?;

    Category::factory()
        .count(20)
        .for_(Category::user, &user)
        .create()
        .await?;

    let insurance = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::name.eq("Insurance"))
        .count()
        .await?;
    assert_eq!(insurance, 1);

    Ok(())
}

#[laravel::test]
async fn the_tree_service_expands_a_parent_id_to_include_all_descendants(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let root = Category::factory()
        .state(|category, _| category.r#type(CategoryType::Expense))
        .for_(Category::user, &user)
        .create()
        .await?;
    let child = Category::factory().child_of(&root).create().await?;
    let grandchild = Category::factory().child_of(&child).create().await?;
    Category::factory().for_(Category::user, &user).create().await?;

    let mut descendants: Vec<Uuid> = root.descendant_ids().await?;
    descendants.sort();
    let mut expected = vec![child.id, grandchild.id];
    expected.sort();

    assert_eq!(descendants, expected);
    assert_eq!(grandchild.depth().await?, 3);
    assert_eq!(root.subtree_depth().await?, 3);
    assert!(root.would_create_cycle(grandchild.id).await?);
    assert!(!child.would_create_cycle(root.id).await?);

    Ok(())
}

#[laravel::test]
async fn default_categories_are_created_after_one_lookup(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    let log = QueryLog::start();

    create_default_categories(&mut user, "en").await?;

    let queries = log.take();
    let lookups = queries
        .iter()
        .filter(|sql| sql.starts_with("select") && sql.contains("from `categories`"));
    assert_eq!(lookups.count(), 1, "{queries:#?}");
    assert_eq!(categories_of(&user).await?.len(), 65);

    Ok(())
}

/// Two requests race past the `unique` rule, and the index refuses the second one.
#[laravel::test]
async fn a_category_name_taken_meanwhile_is_a_validation_error(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let other = User::factory().create().await?;
    create!(Category::factory() { user_id: other.id, name: "Healthcare" }).await?;
    let taken = create!(Category::factory() { user_id: other.id, name: "Healthcare" })
        .await
        .expect_err("the name is taken");
    db::manager().before_executing(move |query| {
        if query.sql.starts_with("insert into `categories`") {
            return Err(taken.clone());
        }

        Ok(())
    });

    app.post("/settings/categories")
        .acting_as(&user)
        .json(json!({
            "name": "Healthcare",
            "icon": "Heart",
            "color": "pink",
            "type": "expense",
            "cashflow_direction": "hidden",
        }))
        .await
        .assert_invalid(&["name"]);

    Ok(())
}
