//! The `user:*` support commands: `user:delete`, ported from `tests/Feature/DeleteUserCommandTest.php`;
//! `user:delete-manual-account-data`, from
//! `tests/Feature/Console/DeleteManualAccountDataCommandTest.php`; and `user:setup-main`, from
//! `tests/Feature/Console/SetupMainUserCommandTest.php`. Enable Banking is always faked.

use app::enums::BankingConnectionStatus;
use app::models::concerns::SoftDeletes;
use app::models::{
    Account, AccountBalance, AutomationRule, BankingConnection, Category, Subscription, Transaction, User,
};
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

use crate::support;

fn app_with_enable_banking() -> Application {
    support::with_enable_banking(app::testing::configure()).create()
}

const CONFIRM_DELETE: &str =
    "Are you sure you want to mark user 'Test User' (test@example.com) as deleted? Their data will be preserved.";
const DELETED: &str = "User 'test@example.com' has been marked as deleted. Their data remains in the database.";
const CANCELLED: &str = "Deletion cancelled. Pass --force to confirm without being prompted.";

fn april_22(app: &Application) {
    app.travel_to("2026-04-22T10:51:24Z".parse::<Timestamp>().expect("a timestamp"));
}

async fn test_user(email: &str, name: &str) -> laravel::Result<User> {
    create!(User::factory().onboarded() { email: email, name: name }).await
}

async fn subscription_of(user: &User, status: &str) -> laravel::Result<Subscription> {
    create!(Subscription {
        user_id: user.id,
        r#type: "default",
        stripe_id: format!("sub_{status}_{}", user.id),
        stripe_status: status,
        stripe_price: Some("price_test123".to_owned()),
        quantity: Some(1),
    })
    .await
}

#[laravel::test]
async fn marks_user_as_deleted_preserves_data_and_prefixes_email_with_timestamp_when_confirmed(
    app: Application,
) -> laravel::Result<()> {
    april_22(&app);
    let user = test_user("test@example.com", "Test User").await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
    create!(AccountBalance::factory() { account_id: account.id }).await?;
    create!(Category::factory() { user_id: user.id }).await?;
    create!(AutomationRule::factory() { user_id: user.id }).await?;

    app.command("user:delete test@example.com")
        .expects_confirmation(CONFIRM_DELETE, true)
        .await
        .assert_successful()
        .assert_output_contains(DELETED);

    let deleted = user.fresh().await?.unwrap();
    assert!(deleted.is_deleted());
    assert_eq!(deleted.email, "20260422105124_test@example.com");
    assert!(
        !User::query()
            .filter(User::email.eq("test@example.com"))
            .exists()
            .await?
    );
    assert_eq!(
        Transaction::query()
            .filter(Transaction::user_id.eq(user.id))
            .count()
            .await?,
        1
    );
    assert_eq!(
        AccountBalance::query()
            .filter(AccountBalance::account_id.eq(account.id))
            .count()
            .await?,
        1
    );
    assert_eq!(
        Category::query().filter(Category::user_id.eq(user.id)).count().await?,
        1
    );
    assert_eq!(
        AutomationRule::query()
            .filter(AutomationRule::user_id.eq(user.id))
            .count()
            .await?,
        1
    );

    Ok(())
}

#[laravel::test]
async fn shows_error_when_user_not_found(app: Application) -> laravel::Result<()> {
    app.command("user:delete nonexistent@example.com")
        .await
        .assert_failed()
        .assert_output_contains("User with email 'nonexistent@example.com' not found.");

    Ok(())
}

#[laravel::test]
async fn shows_error_when_the_user_whose_manual_data_goes_is_not_found(app: Application) -> laravel::Result<()> {
    app.command("user:delete-manual-account-data nobody@example.com")
        .await
        .assert_failed()
        .assert_output_contains("User with email 'nobody@example.com' not found.");

    Ok(())
}

#[laravel::test]
async fn marks_user_as_deleted_without_associated_data(app: Application) -> laravel::Result<()> {
    april_22(&app);
    let user = test_user("test@example.com", "Test User").await?;

    app.command("user:delete test@example.com")
        .expects_confirmation(CONFIRM_DELETE, true)
        .await
        .assert_successful()
        .assert_output_contains(DELETED);

    assert_eq!(user.fresh().await?.unwrap().email, "20260422105124_test@example.com");

    Ok(())
}

#[laravel::test]
async fn cancels_deletion_when_not_confirmed(app: Application) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;

    app.command("user:delete test@example.com")
        .expects_confirmation(CONFIRM_DELETE, false)
        .await
        .assert_successful()
        .assert_output_contains(CANCELLED);

    assert!(!user.fresh().await?.unwrap().is_deleted());

    Ok(())
}

#[laravel::test]
async fn takes_no_for_an_answer_without_a_terminal(app: Application) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;

    app.command("user:delete test@example.com -n")
        .await
        .assert_successful()
        .assert_output_contains(CANCELLED);

    assert!(!user.fresh().await?.unwrap().is_deleted());

    Ok(())
}

#[laravel::test]
async fn leaves_an_already_deleted_user_as_it_is(app: Application) -> laravel::Result<()> {
    let mut user = test_user("test@example.com", "Test User").await?;
    update!(user {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    app.command("user:delete test@example.com --force")
        .await
        .assert_successful()
        .assert_output_contains("User 'test@example.com' is already marked as deleted.");

    assert_eq!(user.fresh().await?.unwrap().email, "test@example.com");

    Ok(())
}

#[laravel::test]
async fn does_not_delete_other_users_data(app: Application) -> laravel::Result<()> {
    april_22(&app);
    let deleted = test_user("delete@example.com", "Delete Me").await?;
    let kept = test_user("keep@example.com", "Keep Me").await?;
    create!(Account::factory() { user_id: kept.id }).await?;

    app.command("user:delete delete@example.com --force")
        .await
        .assert_successful();

    assert_eq!(
        deleted.fresh().await?.unwrap().email,
        "20260422105124_delete@example.com"
    );
    assert!(!kept.fresh().await?.unwrap().is_deleted());
    assert_eq!(Account::query().filter(Account::user_id.eq(kept.id)).count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn cancels_a_chargeable_subscription_before_deleting_user_when_confirmed(
    app: Application,
) -> laravel::Result<()> {
    for status in ["active", "past_due", "unpaid", "incomplete"] {
        let email = format!("{status}@example.com");
        let user = test_user(&email, "Subscribed User").await?;
        let subscription = subscription_of(&user, status).await?;

        app.command(&format!("user:delete {email}"))
            .expects_confirmation(
                format!(
                    "Are you sure you want to mark user 'Subscribed User' ({email}) as deleted? Their data will be preserved."
                ),
                true,
            )
            .expects_confirmation(
                format!(
                    "User '{email}' has a chargeable Stripe subscription ({status}). Cancel it before deleting the user?"
                ),
                true,
            )
            .await
            .assert_successful()
            .assert_output_contains(&format!("Cancelled Stripe subscription for '{email}'."))
            .assert_output_contains(&format!(
                "User '{email}' has been marked as deleted. Their data remains in the database."
            ));

        let subscription = subscription.fresh().await?.unwrap();
        assert_eq!(subscription.stripe_status, "canceled");
        assert!(subscription.ends_at.is_some());
        assert!(user.fresh().await?.unwrap().is_deleted());
    }

    Ok(())
}

#[laravel::test]
async fn cancels_deletion_when_subscription_cancellation_is_not_confirmed(app: Application) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;
    let subscription = subscription_of(&user, "active").await?;

    app.command("user:delete test@example.com")
        .expects_confirmation(CONFIRM_DELETE, true)
        .expects_confirmation(
            "User 'test@example.com' has a chargeable Stripe subscription (active). Cancel it before deleting the user?",
            false,
        )
        .await
        .assert_successful()
        .assert_output_contains(CANCELLED);

    assert!(!user.fresh().await?.unwrap().is_deleted());
    assert_eq!(subscription.fresh().await?.unwrap().stripe_status, "active");

    Ok(())
}

#[laravel::test]
async fn leaves_an_already_cancelled_subscription_alone_instead_of_cutting_its_grace_period_short(
    app: Application,
) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;
    let mut subscription = subscription_of(&user, "active").await?;
    let ends_at = laravel::now().timestamp() + (7 * 24).hours();
    update!(subscription { ends_at: ends_at }).await?;

    app.command("user:delete test@example.com")
        .expects_confirmation(CONFIRM_DELETE, true)
        .await
        .assert_successful()
        .assert_output_contains(DELETED);

    let subscription = subscription.fresh().await?.unwrap();
    assert_eq!(subscription.stripe_status, "active");
    let date = |at: Timestamp| at.strftime("%F").to_string();
    assert_eq!(subscription.ends_at.map(date), Some(date(ends_at)));
    assert!(user.fresh().await?.unwrap().is_deleted());

    Ok(())
}

#[laravel::test(app = app_with_stripe)]
async fn cancels_a_subscription_stripe_holds_before_deleting_the_user(app: Application) -> laravel::Result<()> {
    let stripe = http::fake().prevent_stray_requests().with(
        "https://api.stripe.com/v1/subscriptions/*",
        json!({ "status": "canceled" }),
    );
    let (user, subscription) = stripe_subscriber().await?;

    app.command("user:delete test@example.com --force")
        .await
        .assert_successful()
        .assert_output_contains("Cancelled Stripe subscription for 'test@example.com'.");

    stripe.assert_sent_count(1);
    stripe.assert_sent(|request| request.method().as_str() == "DELETE" && request.url().ends_with("?prorate=true"));
    assert_eq!(subscription.fresh().await?.unwrap().stripe_status, "canceled");
    assert!(user.fresh().await?.unwrap().is_deleted());

    Ok(())
}

#[laravel::test(app = app_with_stripe)]
async fn leaves_the_user_alone_when_stripe_can_not_cancel(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().with(
        "*",
        http::response()
            .status(500)
            .json(json!({ "error": { "message": "Down" } })),
    );
    let (user, subscription) = stripe_subscriber().await?;

    app.command("user:delete test@example.com --force")
        .await
        .assert_failed();

    assert_eq!(subscription.fresh().await?.unwrap().stripe_status, "active");
    assert!(!user.fresh().await?.unwrap().is_deleted());

    Ok(())
}

fn app_with_stripe() -> Application {
    app::testing::configure()
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

async fn stripe_subscriber() -> laravel::Result<(User, Subscription)> {
    let mut user = test_user("test@example.com", "Test User").await?;
    update!(user {
        stripe_id: Some("cus_real".to_owned())
    })
    .await?;
    let subscription = subscription_of(&user, "active").await?;

    Ok((user, subscription))
}

#[laravel::test(app = app_with_enable_banking)]
async fn revokes_enable_banking_connections_before_deleting_user_when_confirmed(
    app: Application,
) -> laravel::Result<()> {
    let provider = http::fake().with("api.enablebanking.com/sessions/*", json!({}));
    let user = test_user("test@example.com", "Test User").await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        banking_connection_id: Some(connection.id),
        external_account_id: Some("ext-123".to_owned()),
    })
    .await?;

    app.command("user:delete test@example.com")
        .expects_confirmation(CONFIRM_DELETE, true)
        .expects_confirmation(
            "User 'test@example.com' has 1 Enable Banking connection(s). Revoke them and keep linked accounts as manual accounts?",
            true,
        )
        .await
        .assert_successful()
        .assert_output_contains("Revoked 1 Enable Banking connection(s) for 'test@example.com'.")
        .assert_output_contains(DELETED);

    assert_eq!(provider.sent().len(), 1);
    let connection = connection.fresh().await?.unwrap();
    assert_eq!(connection.status, BankingConnectionStatus::Revoked);
    assert!(connection.is_deleted());
    let account = account.fresh().await?.unwrap();
    assert_eq!(
        (account.banking_connection_id, account.external_account_id),
        (None, None)
    );
    assert!(user.fresh().await?.unwrap().is_deleted());

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn cancels_deletion_when_enable_banking_revocation_is_not_confirmed(app: Application) -> laravel::Result<()> {
    let provider = http::fake();
    let user = test_user("test@example.com", "Test User").await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;

    app.command("user:delete test@example.com")
        .expects_confirmation(CONFIRM_DELETE, true)
        .expects_confirmation(
            "User 'test@example.com' has 1 Enable Banking connection(s). Revoke them and keep linked accounts as manual accounts?",
            false,
        )
        .await
        .assert_successful()
        .assert_output_contains(CANCELLED);

    assert!(provider.sent().is_empty());
    assert!(!connection.fresh().await?.unwrap().is_deleted());
    assert!(!user.fresh().await?.unwrap().is_deleted());

    Ok(())
}

#[laravel::test(app = app_with_enable_banking)]
async fn cancels_the_subscription_and_revokes_the_enable_banking_connections_when_forced(
    app: Application,
) -> laravel::Result<()> {
    april_22(&app);
    let provider = http::fake().with("api.enablebanking.com/sessions/*", json!({}));
    let user = test_user("test@example.com", "Test User").await?;
    let subscription = subscription_of(&user, "active").await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;

    app.command("user:delete test@example.com --force")
        .await
        .assert_successful()
        .assert_output_missing(CANCELLED)
        .assert_output_contains("Cancelled Stripe subscription for 'test@example.com'.")
        .assert_output_contains("Revoked 1 Enable Banking connection(s) for 'test@example.com'.")
        .assert_output_contains(DELETED);

    assert_eq!(provider.sent().len(), 1);
    assert_eq!(subscription.fresh().await?.unwrap().stripe_status, "canceled");
    assert_eq!(
        connection.fresh().await?.unwrap().status,
        BankingConnectionStatus::Revoked
    );
    assert_eq!(user.fresh().await?.unwrap().email, "20260422105124_test@example.com");

    Ok(())
}

#[laravel::test]
async fn deletes_the_user_without_any_confirmation_when_forced_so_it_can_run_unattended_from_the_admin_page(
    app: Application,
) -> laravel::Result<()> {
    april_22(&app);
    let user = test_user("test@example.com", "Test User").await?;

    app.command("user:delete test@example.com --force --no-interaction")
        .await
        .assert_successful()
        .assert_output_missing(CANCELLED)
        .assert_output_contains(DELETED);

    assert_eq!(user.fresh().await?.unwrap().email, "20260422105124_test@example.com");

    Ok(())
}

const CONFIRM_PURGE: &str =
    "Delete 3 transaction(s) and 2 balance(s) across 1 non-connected account(s) of 'test@example.com'?";

/// A manual account of the user's, with `transactions` and `balances`.
async fn account_with_data(
    user: &User,
    connected: bool,
    transactions: usize,
    balances: usize,
) -> laravel::Result<Account> {
    let account = if connected {
        create!(Account::factory().connected() { user_id: user.id }).await?
    } else {
        create!(Account::factory() { user_id: user.id }).await?
    };
    for _ in 0..transactions {
        create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
    }
    for _ in 0..balances {
        create!(AccountBalance::factory() { account_id: account.id }).await?;
    }

    Ok(account)
}

async fn data_of(account: &Account) -> laravel::Result<(u64, u64)> {
    Ok((
        Transaction::query()
            .filter(Transaction::account_id.eq(account.id))
            .count()
            .await?,
        AccountBalance::query()
            .filter(AccountBalance::account_id.eq(account.id))
            .count()
            .await?,
    ))
}

#[laravel::test]
async fn deletes_transactions_and_balances_of_non_connected_accounts_only(app: Application) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;
    let manual = account_with_data(&user, false, 3, 2).await?;
    let connected = account_with_data(&user, true, 4, 5).await?;

    app.command("user:delete-manual-account-data test@example.com")
        .expects_confirmation(CONFIRM_PURGE, true)
        .await
        .assert_successful()
        .assert_output_contains("Deleted 3 transaction(s) and 2 balance(s) for 'test@example.com'.");

    assert_eq!(data_of(&manual).await?, (0, 0));
    assert_eq!(data_of(&connected).await?, (4, 5));

    Ok(())
}

#[laravel::test]
async fn does_not_touch_other_users_data(app: Application) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;
    let other = test_user("keep@example.com", "Keep Me").await?;
    let account = account_with_data(&user, false, 3, 2).await?;
    let others = account_with_data(&other, false, 2, 2).await?;

    app.command("user:delete-manual-account-data test@example.com")
        .expects_confirmation(CONFIRM_PURGE, true)
        .await
        .assert_successful();

    assert_eq!(data_of(&account).await?, (0, 0));
    assert_eq!(data_of(&others).await?, (2, 2));

    Ok(())
}

#[laravel::test]
async fn reports_zero_non_connected_accounts_when_the_user_has_only_connected_ones(
    app: Application,
) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;
    account_with_data(&user, true, 1, 1).await?;
    let mut deleted_manual = account_with_data(&user, false, 1, 1).await?;
    update!(deleted_manual {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    app.command("user:delete-manual-account-data test@example.com")
        .await
        .assert_successful()
        .assert_output_contains("User 'test@example.com' has no non-connected accounts.");

    Ok(())
}

#[laravel::test]
async fn cancels_when_not_confirmed(app: Application) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;
    let manual = account_with_data(&user, false, 3, 0).await?;

    app.command("user:delete-manual-account-data test@example.com")
        .expects_confirmation(
            "Delete 3 transaction(s) and 0 balance(s) across 1 non-connected account(s) of 'test@example.com'?",
            false,
        )
        .await
        .assert_successful()
        .assert_output_contains("Deletion cancelled.");

    assert_eq!(data_of(&manual).await?, (3, 0));

    Ok(())
}

#[laravel::test]
async fn counts_and_purges_soft_deleted_transactions(app: Application) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;
    let manual = account_with_data(&user, false, 2, 0).await?;
    let mut deleted = create!(Transaction::factory() { user_id: user.id, account_id: manual.id }).await?;
    update!(deleted {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    app.command("user:delete-manual-account-data test@example.com")
        .expects_confirmation(
            "Delete 3 transaction(s) and 0 balance(s) across 1 non-connected account(s) of 'test@example.com'?",
            true,
        )
        .await
        .assert_successful();

    assert_eq!(data_of(&manual).await?, (0, 0));

    Ok(())
}

/// Runs `user:setup-main` for `user` on the files in `local`.
fn setup_main(app: &Application, user: &User, local: &LocalPath) -> laravel::testing::TestCommand {
    app.command(&format!("user:setup-main {} --path={}", user.id, local.display()))
}

/// A throwaway directory for `--path`, so no test reads the developer's real `.local`.
struct LocalPath(std::path::PathBuf);

impl LocalPath {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "setup-main-user-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("a clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).expect("a temporary directory");
        Self(path)
    }

    fn put(&self, file: &str, contents: impl AsRef<[u8]>) {
        std::fs::write(self.0.join(file), contents).expect("a written file");
    }

    fn display(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for LocalPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn names_of_categories(user: &User) -> laravel::Result<Vec<String>> {
    let mut names: Vec<String> = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|category| category.name)
        .collect();
    names.sort();

    Ok(names)
}

#[laravel::test]
async fn finds_the_user_by_uuid_or_email(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    let user = test_user("test@example.com", "Test User").await?;

    for identifier in [
        user.id.to_string(),
        user.id.to_string().to_uppercase(),
        user.email.clone(),
    ] {
        app.command(&format!("user:setup-main {identifier} --path={}", local.display()))
            .await
            .assert_successful()
            .assert_output_contains("Found user: Test User (test@example.com)")
            .assert_output_contains(&format!("No JSON files found in {}", local.display()));
    }

    Ok(())
}

#[laravel::test]
async fn asks_for_user_identifier_when_not_provided_as_argument(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    test_user("test@example.com", "Test User").await?;

    app.command(&format!("user:setup-main --path={}", local.display()))
        .expects_question("Enter user UUID or email", "test@example.com")
        .await
        .assert_successful()
        .assert_output_contains("Found user: Test User (test@example.com)");

    Ok(())
}

#[laravel::test]
async fn fails_when_the_user_is_not_found(app: Application) -> laravel::Result<()> {
    let mut deleted = test_user("deleted@example.com", "Deleted").await?;
    update!(deleted {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    for identifier in [
        "00000000-0000-0000-0000-000000000000",
        "nonexistent@example.com",
        "deleted@example.com",
    ] {
        app.command(&format!("user:setup-main {identifier}"))
            .await
            .assert_failed()
            .assert_output_contains(&format!("User not found: {identifier}"));
    }

    Ok(())
}

#[laravel::test]
async fn imports_categories_from_json_file(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    let user = test_user("test@example.com", "Test User").await?;
    local.put(
        "categories.json",
        json!([
            { "name": "Food", "icon": "Utensils", "color": "red", "created_at": "2025-11-14T14:20:48.000000Z" },
            { "name": "Transportation", "icon": "Bus", "color": "amber", "type": "income" },
        ])
        .to_string(),
    );

    setup_main(&app, &user, &local)
        .await
        .assert_successful()
        .assert_output_contains("  ✓ Imported 2 categories");

    assert_eq!(names_of_categories(&user).await?, ["Food", "Transportation"]);

    Ok(())
}

#[laravel::test]
async fn imports_data_for_existing_user_with_existing_categories(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    let user = test_user("test@example.com", "Test User").await?;
    create!(Category::factory() { user_id: user.id, name: "Existing Category" }).await?;
    local.put(
        "categories.json",
        json!([{ "name": "New Category", "icon": "Star", "color": "blue" }]).to_string(),
    );

    setup_main(&app, &user, &local).await.assert_successful();

    assert_eq!(names_of_categories(&user).await?, ["Existing Category", "New Category"]);

    Ok(())
}

#[laravel::test]
async fn imports_automation_rules_from_json_file(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    let user = test_user("test@example.com", "Test User").await?;
    local.put(
        "categories.json",
        json!([{ "name": "Groceries", "icon": "ShoppingBasket", "color": "red" }]).to_string(),
    );
    local.put(
        "automated_rules.json",
        json!([
            {
                "title": "Groceries Rule",
                "priority": 10,
                "rules_json": "{\"in\":[\"MERCADONA\",{\"var\":\"description\"}]}",
                "action_note": null,
                "category": { "name": "Groceries" },
            },
            { "title": "Orphan Rule", "priority": 1, "rules_json": {}, "category": { "name": "Missing" } },
            { "title": "Loose Rule", "priority": 1, "rules_json": {}, "category": null },
        ])
        .to_string(),
    );

    setup_main(&app, &user, &local)
        .await
        .assert_successful()
        .assert_output_contains("  ! Skipping rule 'Orphan Rule' - category 'Missing' not found")
        .assert_output_contains("  ! Skipping rule 'Loose Rule' - no category name")
        .assert_output_contains("  ✓ Imported 1 automation rules (2 skipped)");

    let rules = AutomationRule::query()
        .filter(AutomationRule::user_id.eq(user.id))
        .get()
        .await?;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].title, "Groceries Rule");
    assert_eq!(rules[0].priority, 10);
    assert_eq!(
        rules[0].rules_json,
        json!("{\"in\":[\"MERCADONA\",{\"var\":\"description\"}]}")
    );
    let category = Category::query()
        .filter(Category::id.eq(rules[0].action_category_id.expect("a category")))
        .first()
        .await?
        .expect("the category");
    assert_eq!(category.name, "Groceries");

    Ok(())
}

#[laravel::test]
async fn skips_automation_rules_when_category_is_not_found(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    let user = test_user("test@example.com", "Test User").await?;
    local.put(
        "automated_rules.json",
        json!([{
            "title": "Orphan Rule",
            "priority": 10,
            "rules_json": "{\"in\":[\"TEST\",{\"var\":\"description\"}]}",
            "action_note": null,
            "category": { "name": "Non Existent Category" },
        }])
        .to_string(),
    );

    setup_main(&app, &user, &local)
        .await
        .assert_successful()
        .assert_output_contains("  ! Skipping rule 'Orphan Rule' - category 'Non Existent Category' not found");

    assert_eq!(
        AutomationRule::query()
            .filter(AutomationRule::user_id.eq(user.id))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn handles_missing_local_directory_gracefully(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    let user = test_user("test@example.com", "Test User").await?;
    let missing = format!("{}/missing", local.display());

    app.command(&format!("user:setup-main {} --path={missing}", user.id))
        .await
        .assert_successful()
        .assert_output_contains(&format!("Directory not found: {missing}"));

    Ok(())
}

#[laravel::test]
async fn reads_the_local_directory_of_the_project_when_no_path_is_given(app: Application) -> laravel::Result<()> {
    let user = test_user("test@example.com", "Test User").await?;
    let local = app::console::user_setup::project_root().join(".local");
    if local.is_dir() {
        return Ok(());
    }

    app.command(&format!("user:setup-main {}", user.id))
        .await
        .assert_successful()
        .assert_output_contains(&format!("Directory not found: {}", local.to_string_lossy()));

    Ok(())
}

#[laravel::test]
async fn skips_a_file_that_is_not_a_json_array_and_keeps_importing_the_rest(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    let user = test_user("test@example.com", "Test User").await?;
    local.put("categories.json", "{not json");
    local.put("automated_rules.json", "\"a string\"");
    local.put("extra.json", "[]");
    local.put(".hidden.json", "[]");

    setup_main(&app, &user, &local)
        .await
        .assert_successful()
        .assert_output_contains("  ✗ Failed to parse categories.json: Syntax error")
        .assert_output_contains("  ✗ Invalid data format in automated_rules.json")
        .assert_output_contains("  ! Skipping extra.json (no importer defined)")
        .assert_output_missing(".hidden.json")
        .assert_output_contains("✓ Main user setup completed successfully!");

    assert_eq!(
        AutomationRule::query()
            .filter(AutomationRule::user_id.eq(user.id))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn stops_at_a_category_the_export_left_incomplete(app: Application) -> laravel::Result<()> {
    let local = LocalPath::new();
    let user = test_user("test@example.com", "Test User").await?;
    local.put(
        "categories.json",
        json!([
            { "name": "Food", "icon": "Utensils", "color": "red" },
            { "name": "No colour", "icon": "Bus" },
            { "name": "Never reached", "icon": "Bus", "color": "blue" },
        ])
        .to_string(),
    );

    setup_main(&app, &user, &local).await.assert_failed();

    assert_eq!(names_of_categories(&user).await?, ["Food"]);

    Ok(())
}
