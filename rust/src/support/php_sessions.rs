//! The `database` session driver over the PHP app's `sessions` table.
//!
//! The framework's own `database` driver writes `last_activity` as a timestamp, where PHP's
//! `DatabaseSessionHandler` keeps Unix seconds in an `int` column. This store keeps PHP's shape, so
//! both backends share the table without a migration, and either's cleanup deletes what expired in
//! both.
//!
//! Only the rows are shared, never a session: PHP `serialize()`s it, Rust keeps JSON, and their
//! cookies have different names (`rust/README.md`, "Signing in"). The payload says which rows are
//! Rust's, so one of PHP's is never read, nor written over, as a session of this app.

use std::time::Duration;

use laravel::config::session::Session as Settings;
use laravel::db::{self, Builder, col, values};
use laravel::session::{Identity, SessionStore, Write};
use serde_json::Value;

/// What a payload of Rust's starts with: base64, PHP's payloads, has no colon.
const RUST_PAYLOAD: &str = "rust:";

/// How much of the user agent PHP keeps.
const USER_AGENT_LENGTH: usize = 500;

pub struct PhpDatabaseSessions {
    connection: Option<String>,
    table: String,
}

impl PhpDatabaseSessions {
    /// The store of `SESSION_CONNECTION` and `SESSION_TABLE`.
    #[must_use]
    pub fn new(settings: &Settings) -> Self {
        Self {
            connection: settings.connection.clone(),
            table: settings.table.clone(),
        }
    }

    fn sessions(&self) -> laravel::Result<Builder> {
        let connection = match &self.connection {
            Some(name) => db::connection(name)?,
            None => db::default_connection()?,
        };

        Ok(connection.table(self.table.as_str()))
    }
}

// `destroy_others` keeps its default, which does nothing: in PHP a password change leaves the other
// sessions signed in, and here it would delete PHP's too.
impl SessionStore for PhpDatabaseSessions {
    async fn read(&self, id: &str, lifetime: Duration) -> laravel::Result<Option<String>> {
        let payload: Option<String> = self
            .sessions()?
            .select(["payload"])
            .filter(col("id").eq(id) & col("last_activity").ge(idle_since(lifetime)))
            .use_write_connection()
            .into_query()
            .retry_on_lost_connection()
            .scalar()
            .await?;

        Ok(payload.and_then(|payload| payload.strip_prefix(RUST_PAYLOAD).map(str::to_owned)))
    }

    async fn write(
        &self,
        id: &str,
        payload: String,
        _lifetime: Duration,
        identity: &Identity,
        write: Write,
    ) -> laravel::Result<()> {
        let row = values! {
            user_id: identity.user_id().and_then(Value::as_str).map(str::to_owned),
            ip_address: identity.ip_address().map(|ip| ip.to_string()),
            user_agent: identity.user_agent().map(|agent| agent.chars().take(USER_AGENT_LENGTH).collect::<String>()),
            payload: format!("{RUST_PAYLOAD}{payload}"),
            last_activity: now(),
        };

        match write {
            // Not an upsert: a logout that ran meanwhile stays logged out.
            Write::Existing => self.sessions()?.filter(col("id").eq(id)).update(row).await?,
            Write::New => {
                let updates = ["user_id", "ip_address", "user_agent", "payload", "last_activity"];
                self.sessions()?.upsert(row.set("id", id), ["id"], updates).await?
            }
        };

        Ok(())
    }

    async fn destroy(&self, id: &str) -> laravel::Result<()> {
        self.sessions()?.filter(col("id").eq(id)).delete().await?;

        Ok(())
    }

    async fn collect_garbage(&self, lifetime: Duration) -> laravel::Result<()> {
        self.sessions()?
            .filter(col("last_activity").le(idle_since(lifetime)))
            .delete()
            .await?;

        Ok(())
    }
}

fn now() -> i64 {
    laravel::now().timestamp().as_second()
}

/// The last activity before which a session has expired.
fn idle_since(lifetime: Duration) -> i64 {
    now().saturating_sub(i64::try_from(lifetime.as_secs()).unwrap_or(i64::MAX))
}
