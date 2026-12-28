use laravel::db::{self, col, values};
use laravel::testing::prelude::*;

/// A test database is built from the schema dump, like production was by the PHP migrations: its
/// `migrations` table already lists every PHP migration. `migrate` there must leave it alone, as it
/// will on production at the cutover (README.md, "The database schema").
#[laravel::test]
async fn migrating_a_database_the_legacy_migrations_built_changes_nothing(app: Application) {
    app.command("migrate --force")
        .await
        .assert_successful()
        .assert_error_output_missing("Loading schema dump")
        .assert_error_output_contains("No pending migrations found.");
}

#[laravel::test]
async fn the_legacy_migrations_count_as_squashed_into_the_schema_dump(app: Application) {
    app.command("migrate:status")
        .await
        .assert_successful()
        .assert_error_output_contains("migrations are squashed into the schema dump.")
        .assert_error_output_missing("ran, not registered");
}

#[laravel::test]
async fn checking_the_schema_passes_with_every_migration_and_some_legacy_ones(app: Application) -> laravel::Result<()> {
    db::table("migrations")
        .insert(values! { migration: "2099_01_01_000000_a_newer_one_of_phps", batch: 2 })
        .await?;

    app.command("schema:check").await.assert_successful();

    Ok(())
}

#[laravel::test]
async fn checking_the_schema_fails_and_names_what_a_database_behind_lacks(app: Application) -> laravel::Result<()> {
    let name: String = db::table("migrations")
        .order_by(col("id").desc())
        .value("migration")
        .await?
        .expect("the dump records its migrations");
    db::table("migrations")
        .filter(col("migration").eq(name.as_str()))
        .delete()
        .await?;

    let ran = app.command("schema:check").await;

    ran.assert_exit_code(1);
    assert!(ran.output().contains(&name), "{}", ran.output());
    assert_eq!(
        db::table("migrations")
            .filter(col("migration").eq(name))
            .count()
            .await?,
        0,
        "it must not migrate"
    );

    Ok(())
}
