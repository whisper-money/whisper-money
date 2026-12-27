//! `agent:db`, ported from `tests/Feature/Console/AgentDatabaseCommandTest.php`. What it prints for
//! each type of value is checked against PHP in `agent_db_parity.rs`.

use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;

/// Nothing listens there: enough to tell which connection a query goes to.
fn with_unreachable_production() -> Application {
    app::testing::configure()
        .with_env("PROD_DB_URL", "mysql://reader:secret@127.0.0.1:1/whisper_money")
        .create()
}

fn without_production() -> Application {
    app::testing::configure().with_env("PROD_DB_URL", "").create()
}

#[laravel::test]
async fn agent_db_runs_a_query_and_prints_the_result(app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "agent-db@example.com" }).await?;

    for format in [None, Some("--format=table")] {
        let query = "select email, created_at from users where email = 'agent-db@example.com'";
        app.command_args(["agent:db", query].into_iter().chain(format))
            .await
            .assert_output_contains("agent-db@example.com")
            .assert_successful();
    }

    Ok(())
}

#[laravel::test]
async fn agent_db_prints_tags_as_they_are_and_asks_to_cast_what_it_cannot_read(app: Application) {
    app.command_args([
        "agent:db",
        "select '<info>x</info>' as tag, cast('10:00:00.25' as time(2)) as at",
    ])
    .await
    .assert_output_contains(r#""tag": "<info>x</info>""#)
    .assert_output_contains(r#""at": "10:00:00.250000""#)
    .assert_successful();

    app.command_args(["agent:db", "select sec_to_time(-90000) as gap"])
        .await
        .assert_output_contains("Can't read the value of `gap`: select it with cast(… as char).")
        .assert_failed();
}

#[laravel::test(app = with_unreachable_production)]
async fn agent_db_queries_production_only_when_asked(app: Application) {
    app.command_args(["agent:db", "select 1 as one"])
        .await
        .assert_successful();

    app.command_args(["agent:db", "--prod", "select 1 as one"])
        .await
        .assert_output_missing("\"one\"")
        .assert_output_missing("secret")
        .assert_failed();
}

#[laravel::test(app = without_production)]
async fn agent_db_never_falls_back_to_another_database_for_production(app: Application) {
    app.command_args(["agent:db", "--prod", "select 1 as one"])
        .await
        .assert_output_missing("\"one\"")
        .assert_failed();
}
