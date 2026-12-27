//! The `redis` session driver, under keys of its own beside PHP's.
//!
//! PHP keeps a session at `<REDIS_PREFIX><CACHE_PREFIX><id>`; this store keeps Rust's at
//! `<REDIS_PREFIX>rust-session:<id>`, so neither app ever reads or writes over the other's. As in
//! PHP, the session lives in the connection `SESSION_CONNECTION` names (the default one unless
//! set), and Redis expires it after `SESSION_LIFETIME` idle minutes.
//!
//! In the place of the framework's `redis` driver, which keys a session by `CACHE_PREFIX` alone: no
//! `REDIS_PREFIX`, and nothing that says it is Rust's.

use std::time::Duration;

use laravel::config::session::Session as Settings;
use laravel::redis::client::{ExistenceCheck, SetExpiry, SetOptions};
use laravel::redis::{self, Commands, Connection};
use laravel::session::{Identity, SessionStore, Write};

use crate::config::redis::RedisKeys;

/// What Rust's session keys start with after `REDIS_PREFIX`.
const KEY_PREFIX: &str = "rust-session:";

pub struct RedisSessions {
    connection: Option<String>,
    prefix: String,
}

impl RedisSessions {
    /// The store of `SESSION_CONNECTION` and `REDIS_PREFIX`.
    #[must_use]
    pub fn new(settings: &Settings, keys: &RedisKeys) -> Self {
        Self {
            connection: settings.connection.clone(),
            prefix: format!("{}{KEY_PREFIX}", keys.prefix),
        }
    }

    /// The Redis key of a session.
    #[must_use]
    pub fn key(&self, id: &str) -> String {
        format!("{}{id}", self.prefix)
    }

    fn connection(&self) -> laravel::Result<Connection> {
        match &self.connection {
            Some(name) => redis::connection(name),
            None => redis::default_connection(),
        }
    }
}

/// A lifetime as Redis takes it, which refuses `PX 0` and anything past `i64::MAX`.
fn milliseconds(lifetime: Duration) -> u64 {
    u64::try_from(lifetime.as_millis())
        .unwrap_or(u64::MAX)
        .clamp(1, i64::MAX.cast_unsigned() / 2)
}

// `destroy_others` keeps its default, which does nothing: in PHP a password change leaves the other
// sessions signed in (`src/http/session_users.rs`). `collect_garbage` too: Redis expires the keys.
impl SessionStore for RedisSessions {
    async fn read(&self, id: &str, _lifetime: Duration) -> laravel::Result<Option<String>> {
        Ok(self.connection()?.get(self.key(id)).await?)
    }

    async fn write(
        &self,
        id: &str,
        payload: String,
        lifetime: Duration,
        _identity: &Identity,
        write: Write,
    ) -> laravel::Result<()> {
        let mut options = SetOptions::default().with_expiration(SetExpiry::PX(milliseconds(lifetime)));
        // Only rewrite a session that's still stored: a logout that ran meanwhile stays logged out.
        if write == Write::Existing {
            options = options.conditional_set(ExistenceCheck::XX);
        }
        self.connection()?.set_options(self.key(id), payload, options).await?;

        Ok(())
    }

    async fn destroy(&self, id: &str) -> laravel::Result<()> {
        self.connection()?.del(self.key(id)).await?;

        Ok(())
    }
}
