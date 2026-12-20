//! The support and backfill commands: `categories:reset`, ported from
//! `tests/Feature/Console/ResetUserCategoriesCommandTest.php`; `app:backfill-user-currency-code`,
//! from `tests/Feature/Console/BackfillUserCurrencyCodeCommandTest.php`; and `spaces:backfill`,
//! from `tests/Feature/Spaces/SpaceFoundationTest.php`.

use app::enums::{CategoryCashflowDirection, CategoryType};
use app::models::concerns::SoftDeletes;
use app::models::{Account, Category, Space, User};
use app::support::php_str::is_php_email;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

async fn categories_of(user: &User) -> laravel::Result<Vec<Category>> {
    Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .get()
        .await
}

#[laravel::test]
async fn command_resets_the_categories_of_a_user(app: Application) -> laravel::Result<()> {
    for (by_email, existing, deleted_line) in [
        (false, 5, "Deleted 5 existing categories."),
        (true, 3, "Deleted 3 existing categories."),
        (false, 0, "No existing categories found."),
    ] {
        let user = create!(User::factory() { email: format!("test{existing}@example.com") }).await?;
        for _ in 0..existing {
            create!(Category::factory() { user_id: user.id }).await?;
        }
        let identifier = if by_email {
            user.email.clone()
        } else {
            user.id.to_string()
        };

        app.command(&format!("categories:reset {identifier}"))
            .await
            .assert_successful()
            .assert_output_contains(&format!(
                "Resetting categories for user: {} ({})",
                user.name, user.email
            ))
            .assert_output_contains(deleted_line)
            .assert_output_contains("Created 65 default categories.")
            .assert_output_contains("✓ Categories reset successfully!");

        let categories = categories_of(&user).await?;
        assert_eq!(categories.len(), 65);
        let named = |name: &str| categories.iter().find(|category| category.name == name);
        for name in ["Food", "Transportation", "Salary", "Insurance"] {
            assert!(named(name).is_some(), "{name}");
        }
        let investments = named("Investments").expect("seeded");
        assert_eq!(
            (investments.r#type, investments.cashflow_direction),
            (CategoryType::Investment, CategoryCashflowDirection::Outflow)
        );
        let relatives = named("From account of relatives").expect("seeded");
        assert_eq!(
            (relatives.r#type, relatives.cashflow_direction),
            (CategoryType::Transfer, CategoryCashflowDirection::Inflow)
        );
    }

    Ok(())
}

#[laravel::test]
async fn resetting_also_clears_the_deleted_categories_but_does_not_count_them(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    create!(Category::factory() { user_id: user.id, name: "Mine" }).await?;
    let mut deleted = create!(Category::factory() { user_id: user.id, name: "Gone" }).await?;
    deleted.update().deleted_at(Some(laravel::now())).await?;

    app.command(&format!("categories:reset {}", user.email))
        .await
        .assert_successful()
        .assert_output_contains("Deleted 1 existing categories.");

    let names: Vec<_> = Category::query()
        .filter(Category::user_id.eq(user.id))
        .get()
        .await?
        .into_iter()
        .map(|category| category.name)
        .collect();
    assert_eq!(names.len(), 65);
    assert!(!names.iter().any(|name| name == "Gone" || name == "Mine"));

    Ok(())
}

#[laravel::test]
async fn command_fails_when_the_user_is_not_found(app: Application) -> laravel::Result<()> {
    let deleted = User::factory().create().await?;
    deleted.clone().update().deleted_at(Some(laravel::now())).await?;

    for identifier in [
        "99999",
        "nonexistent@example.com",
        &deleted.email,
        &deleted.id.to_string(),
    ] {
        app.command(&format!("categories:reset {identifier}"))
            .await
            .assert_exit_code(1)
            .assert_output_contains(&format!("User not found: {identifier}"));
    }

    Ok(())
}

#[test]
fn reads_an_email_as_php_filter_var_does() {
    for valid in [
        "test@example.com",
        "a.b+c@sub.example.co",
        "x@xn--bcher-kva.example",
        "o'neil@ex-ample.com",
    ] {
        assert!(is_php_email(valid), "{valid}");
    }
    for invalid in [
        "99999",
        "dé@example.com",
        "a@localhost",
        "a..b@example.com",
        ".a@example.com",
        "a@-x.com",
        "a@x.1com",
        " a@x.com",
        "a@x.com\n",
    ] {
        assert!(!is_php_email(invalid), "{invalid}");
    }
    assert!(!is_php_email(&format!("{}@example.com", "a".repeat(65))));
}

#[laravel::test]
async fn finds_no_user_to_backfill_as_every_user_has_a_currency(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { currency_code: "USD" }).await?;
    create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;

    let output = app
        .command("app:backfill-user-currency-code")
        .await
        .assert_successful()
        .output()
        .to_owned();

    assert_eq!(
        output,
        "Starting currency code backfill...\nNo users found that need currency code backfill.\n"
    );
    assert_eq!(
        User::find(user.id).await?.map(|user| user.currency_code).as_deref(),
        Some("USD")
    );

    Ok(())
}

#[laravel::test]
async fn has_nothing_to_do_on_an_empty_database(app: Application) -> laravel::Result<()> {
    app.command("app:backfill-user-currency-code")
        .await
        .assert_successful()
        .assert_output_contains("No users found that need currency code backfill.");

    Ok(())
}

#[laravel::test]
async fn backfills_legacy_rows_that_predate_spaces(app: Application) -> laravel::Result<()> {
    for soft_deleted in [false, true] {
        let user = User::factory().create().await?;
        let account = create!(Account::factory() { user_id: user.id }).await?;

        // A pre-migration state: no space, no pointers.
        Account::query()
            .filter(Account::id.eq(account.id))
            .update()
            .space_id(None::<Uuid>)
            .await?;
        User::query()
            .filter(User::id.eq(user.id))
            .update()
            .current_space_id(None::<Uuid>)
            .await?;
        Space::query().filter(Space::owner_id.eq(user.id)).delete().await?;
        if soft_deleted {
            User::query()
                .filter(User::id.eq(user.id))
                .update()
                .deleted_at(Some(laravel::now()))
                .await?;
        }

        let output = app
            .command("spaces:backfill")
            .await
            .assert_successful()
            .output()
            .to_owned();
        assert_eq!(
            output,
            "Provisioning personal spaces…\nBackfilling space_id on owned rows…\nDone.\n"
        );

        let backfilled = User::find(user.id).await?.expect("kept");
        assert_eq!(backfilled.is_deleted(), soft_deleted);
        assert!(backfilled.current_space_id.is_some());
        assert_eq!(
            Account::find(account.id).await?.and_then(|account| account.space_id),
            backfilled.current_space_id
        );
    }

    Ok(())
}
