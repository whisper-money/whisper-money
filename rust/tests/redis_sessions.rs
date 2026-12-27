//! The `redis` session driver: Rust's sessions under keys of their own, beside PHP's. Needs a Redis
//! server at `REDIS_HOST` (127.0.0.1 unless set); each test keeps its keys under a prefix of its own.

use std::time::Duration;

use laravel::config::session::Session;
use laravel::redis::client::IntegerReplyOrNoOp;
use laravel::redis::{self, Commands};
use laravel::session::{Identity, SessionStore, Write};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;

use app::config::redis::RedisKeys;
use app::models::User;
use app::support::redis_sessions::RedisSessions;

const LIFETIME: Duration = Duration::from_hours(2);

fn redis_sessions() -> Application {
    let mut bytes = [0_u8; 8];
    getrandom::fill(&mut bytes).expect("random bytes");

    app::testing::configure()
        .with_env("SESSION_DRIVER", "redis")
        .with_env("REDIS_PREFIX", format!("test-{}:", hex::encode(bytes)))
        .with_env("SESSION_LIFETIME", "120")
        .create()
}

fn store() -> RedisSessions {
    let config = laravel::config();
    RedisSessions::new(config.section::<Session>(), config.section::<RedisKeys>())
}

/// The keys of this test's sessions.
async fn session_keys() -> laravel::Result<Vec<String>> {
    let prefix = laravel::config().section::<RedisKeys>().prefix.clone();

    Ok(redis::default_connection()?.keys(format!("{prefix}*")).await?)
}

async fn sign_in(app: &Application, user: &User) -> TestResponse {
    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "password")])
        .await
}

#[laravel::test(app = redis_sessions)]
async fn a_sign_in_lives_in_redis_for_the_session_lifetime(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;

    let signed_in = sign_in(&app, &user).await;
    signed_in.assert_redirect();

    let keys = session_keys().await?;
    assert_eq!(keys.len(), 1);
    let prefix = laravel::config().section::<RedisKeys>().prefix.clone();
    assert!(keys[0].starts_with(&format!("{prefix}rust-session:")), "{}", keys[0]);
    let ttl = redis::default_connection()?.ttl(&keys[0]).await?;
    assert!(
        matches!(ttl, IntegerReplyOrNoOp::IntegerReply(seconds) if (7100..=7200).contains(&seconds)),
        "{ttl:?}"
    );

    app.get("/settings/password")
        .with_cookies_from(&signed_in)
        .await
        .assert_ok()
        .assert_authenticated_as(&user);

    Ok(())
}

#[laravel::test(app = redis_sessions)]
async fn logging_out_deletes_the_session(app: Application) -> laravel::Result<()> {
    let user = User::factory().without_two_factor().create().await?;
    let signed_in = sign_in(&app, &user).await;
    let session = session_keys().await?;

    app.post("/logout")
        .with_cookies_from(&signed_in)
        .await
        .assert_redirect();

    // The guest gets a new session of its own.
    assert!(!session_keys().await?.contains(&session[0]));
    app.get("/settings/password")
        .with_cookies_from(&signed_in)
        .await
        .assert_redirect_to("/login");

    Ok(())
}

#[laravel::test(app = redis_sessions)]
async fn a_destroyed_session_isnt_written_back_and_others_are_kept(_app: Application) -> laravel::Result<()> {
    let identity = Identity::default();
    store()
        .write("ended", "{}".into(), LIFETIME, &identity, Write::New)
        .await?;
    store()
        .write("other", "{}".into(), LIFETIME, &identity, Write::New)
        .await?;

    store().destroy("ended").await?;
    store()
        .write("ended", "{}".into(), LIFETIME, &identity, Write::Existing)
        .await?;
    // A password change elsewhere, as PHP: the other sessions stay signed in.
    store().destroy_others(&json!("someone"), "ended").await?;

    assert_eq!(store().read("ended", LIFETIME).await?, None);
    assert_eq!(store().read("other", LIFETIME).await?.as_deref(), Some("{}"));

    Ok(())
}

#[laravel::test(app = redis_sessions)]
async fn the_image_checks_that_redis_stores_the_sessions(app: Application) -> laravel::Result<()> {
    app.command("session:check").await.assert_successful();
    assert!(session_keys().await?.is_empty());

    Ok(())
}

fn unreachable_redis() -> Application {
    app::testing::configure()
        .with_env("SESSION_DRIVER", "redis")
        .with_env("REDIS_HOST", "127.0.0.1")
        .with_env("REDIS_PORT", "1")
        .create()
}

#[laravel::test(app = unreachable_redis)]
async fn the_check_fails_without_a_redis(app: Application) -> laravel::Result<()> {
    app.command("session:check").await.assert_failed();

    Ok(())
}
