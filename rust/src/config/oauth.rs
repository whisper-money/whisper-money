use crate::config::env_values::{EnvValues, Value};
use crate::parity;

/// The keys access tokens are signed and verified with, and where the authorization server lives.
#[derive(Clone, Debug)]
pub struct OAuth {
    /// `passport.public_key`: the key itself, in PEM, its line breaks maybe written as `\n` (a path
    /// isn't supported). Unset, it is read from `storage/oauth-public.key`, where `passport:keys`
    /// writes it.
    pub public_key: Option<String>,
    /// `passport.private_key`, given as the public one is, or read from `storage/oauth-private.key`.
    pub private_key: Option<String>,
    /// `mcp.authorization_server`: the issuer, when it isn't the host the request was made to.
    pub authorization_server: Option<String>,
}

impl OAuth {
    /// A falsy key (`''`, `'0'`) is read from its file.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        let key = |name: &str| env.value(name, Value::Null).to_truthy_text();

        Self {
            public_key: key("PASSPORT_PUBLIC_KEY"),
            private_key: key("PASSPORT_PRIVATE_KEY"),
            authorization_server: env.value("MCP_AUTHORIZATION_SERVER", Value::Null).to_optional_text(),
        }
    }

    /// `mcp.authorization_server`, with a test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn authorization_server() -> laravel::Result<Option<String>> {
        parity::config("mcp.authorization_server", || {
            laravel::config().section::<Self>().authorization_server.clone()
        })
        .await
    }
}
