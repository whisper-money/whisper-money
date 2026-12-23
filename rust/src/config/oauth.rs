use crate::config::php_env::{PhpEnv, Value};
use crate::parity;

/// `config/passport.php` and the OAuth half of `config/mcp.php`: the keys access tokens are signed
/// and verified with, and where the authorization server lives.
#[derive(Clone, Debug)]
pub struct OAuth {
    /// `passport.public_key`: the key itself, in PEM, its line breaks maybe written as `\n` (a path,
    /// which PHP takes too, isn't supported). Unset, it is read from
    /// `storage/oauth-public.key`, where `passport:keys` writes it.
    pub public_key: Option<String>,
    /// `passport.private_key`, given as the public one is, or read from `storage/oauth-private.key`.
    pub private_key: Option<String>,
    /// `mcp.authorization_server`: the issuer, when it isn't the host the request was made to.
    pub authorization_server: Option<String>,
}

impl OAuth {
    /// `config/passport.php`'s keys and `mcp.authorization_server`. A falsy key (`''`, `'0'`) is
    /// read from its file, as `makeCryptKey()` does.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
        let key = |name: &str| Some(env.value(name, "").to_text()).filter(|key| !(key.is_empty() || key == "0"));

        Self {
            public_key: key("PASSPORT_PUBLIC_KEY"),
            private_key: key("PASSPORT_PRIVATE_KEY"),
            authorization_server: env.value("MCP_AUTHORIZATION_SERVER", Value::Null).to_optional_text(),
        }
    }

    /// `mcp.authorization_server`, with a PHP test's override when the test hooks are on.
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
