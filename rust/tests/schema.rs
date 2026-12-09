use laravel::testing::prelude::*;

/// A test database is built from the schema dump, like production was by the PHP migrations: its
/// `migrations` table already lists every PHP migration. `migrate` there must leave it alone, as it
/// will on production at the cutover (README.md, "The database schema").
#[laravel::test]
async fn migrating_a_database_the_php_migrations_built_changes_nothing(app: Application) {
    app.command("migrate --force")
        .await
        .assert_successful()
        .assert_error_output_missing("Loading schema dump")
        .assert_error_output_contains("No pending migrations found.");
}

#[laravel::test]
async fn the_php_migrations_count_as_squashed_into_the_schema_dump(app: Application) {
    app.command("migrate:status")
        .await
        .assert_successful()
        .assert_error_output_contains("migrations are squashed into the schema dump.")
        .assert_error_output_missing("ran, not registered");
}
