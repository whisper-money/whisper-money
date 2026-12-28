//! The `database` session driver over PHP's `sessions` table, with PHP's own rows in it.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use laravel::config::session::Session;
use laravel::db::{self, col, values};
use laravel::session::SessionStore;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use std::time::Duration;

use app::models::User;
use app::support::session_store::DatabaseSessions;

const NOW: i64 = 1_798_000_000;
const LIFETIME: Duration = Duration::from_hours(2);

fn database_sessions() -> Application {
    app::testing::configure()
        .with_env("SESSION_DRIVER", "database")
        .create()
}

fn store() -> DatabaseSessions {
    DatabaseSessions::new(laravel::config().section::<Session>())
}

/// A row as `DatabaseSessionHandler` writes it.
async fn legacy_session(id: &str, last_activity: i64) -> laravel::Result<String> {
    let payload = STANDARD.encode(r#"a:1:{s:6:"_token";s:3:"php";}"#);
    db::table("sessions")
        .insert(values! { id: id, payload: payload.clone(), last_activity: last_activity })
        .await?;

    Ok(payload)
}

async fn ids() -> laravel::Result<Vec<String>> {
    db::table("sessions").pluck("id").await
}

#[laravel::test(app = database_sessions)]
async fn a_sign_in_fills_the_sessions_columns_and_leaves_legacy_rows_alone(app: Application) -> laravel::Result<()> {
    app.travel_to(Timestamp::from_second(NOW)?);
    let user = User::factory().without_two_factor().create().await?;
    let legacy = legacy_session("php-live", NOW - 60).await?;

    app.post("/login")
        .header("User-Agent", "Walk")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect();

    let rust = db::table("sessions").filter(col("id").ne("php-live"));
    assert_eq!(rust.clone().count().await?, 1);
    let user_id: Option<String> = rust.clone().select(["user_id"]).into_query().scalar().await?;
    assert_eq!(user_id, Some(user.id.to_string()));
    let last_activity: Option<i64> = rust.clone().select(["last_activity"]).into_query().scalar().await?;
    assert_eq!(last_activity, Some(NOW));
    let payload: Option<String> = db::table("sessions")
        .filter(col("id").eq("php-live"))
        .select(["payload"])
        .into_query()
        .scalar()
        .await?;
    assert_eq!(payload, Some(legacy));

    Ok(())
}

#[laravel::test(app = database_sessions)]
async fn legacy_rows_are_never_read_and_only_deleted_once_expired(app: Application) -> laravel::Result<()> {
    app.travel_to(Timestamp::from_second(NOW)?);
    legacy_session("php-live", NOW - 7199).await?;
    legacy_session("php-expired", NOW - 7200).await?;

    assert_eq!(store().read("php-live", LIFETIME).await?, None);
    store().collect_garbage(LIFETIME).await?;
    assert_eq!(ids().await?, ["php-live"]);

    app.travel_to(Timestamp::from_second(NOW + 1)?);
    store().collect_garbage(LIFETIME).await?;
    assert!(ids().await?.is_empty());

    Ok(())
}
