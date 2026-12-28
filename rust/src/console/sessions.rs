//! `session:check`: whether the `redis` session driver reaches its Redis. The image runs it before
//! serving (`docker/rust/README.md`): the connection only opens on the first request, so a wrong
//! host or password would otherwise show as every page failing.

use std::time::Duration;

use laravel::config::session::{Driver, Session};
use laravel::console::{Console, command};
use laravel::session::{Identity, SessionStore, Write};

use super::console_output;
use crate::config::redis::RedisKeys;
use crate::support::redis_sessions::RedisSessions;

/// Fail when the `redis` session driver can't store a session
#[command("session:check")]
pub async fn check_sessions(console: &mut Console) -> laravel::Result<u8> {
    let config = laravel::config();
    if !matches!(config.session.driver, Driver::Redis) {
        console_output::info(console, "The session driver isn't redis: nothing to check.");

        return Ok(0);
    }

    let store = RedisSessions::new(config.section::<Session>(), config.section::<RedisKeys>());
    let stored = round_trip(&store).await;

    match stored {
        Ok(true) => {
            console_output::info(console, "Redis stores the sessions.");
            Ok(0)
        }
        Ok(false) => {
            console_output::error(console, "Redis didn't keep the session it was given.");
            Ok(1)
        }
        Err(error) => {
            console_output::error(console, &format!("Redis doesn't store the sessions: {error}"));
            Ok(1)
        }
    }
}

/// Store a session, read it back and delete it.
async fn round_trip(store: &RedisSessions) -> laravel::Result<bool> {
    let (id, lifetime) = ("session-check", Duration::from_secs(10));
    store
        .write(id, "{}".to_owned(), lifetime, &Identity::default(), Write::New)
        .await?;
    let read = store.read(id, lifetime).await?;
    store.destroy(id).await?;

    Ok(read.is_some())
}
