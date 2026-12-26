use crate::enums::OAuthScope;

/// The surface a personal access token is issued for. Each surface owns an ability namespace
/// (`api:*`, `mcp:*`) and a plaintext prefix, so a token of one surface is never accepted by the
/// other and is recognisable at a glance.
// @parity enum:App\Enums\AccessTokenType
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessTokenType {
    Api,
    Mcp,
}

impl AccessTokenType {
    /// The prefix of a token whose abilities belong to no surface, such as `["*"]`.
    pub const GENERIC_PREFIX: &str = "wm_";

    const ALL: [Self; 2] = [Self::Api, Self::Mcp];

    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Mcp => "mcp",
        }
    }

    #[must_use]
    pub fn prefix(self) -> String {
        format!("{}{}_", Self::GENERIC_PREFIX, self.value())
    }

    /// The OAuth scope that opens this surface.
    #[must_use]
    pub const fn oauth_scope(self) -> OAuthScope {
        match self {
            Self::Api => OAuthScope::Api,
            Self::Mcp => OAuthScope::Mcp,
        }
    }

    /// Whether any of the abilities is in this surface's namespace.
    #[must_use]
    pub fn matches(self, abilities: &[String]) -> bool {
        let namespace = format!("{}:", self.value());

        abilities.iter().any(|ability| ability.starts_with(&namespace))
    }

    /// Whether a token with these abilities is let in at `/mcp`: it carries `mcp:*` abilities, or the
    /// `*` wildcard.
    #[must_use]
    pub fn opens_mcp(abilities: &[String]) -> bool {
        Self::Mcp.matches(abilities) || abilities.iter().any(|ability| ability == "*")
    }

    /// The surface of a token's abilities, or `None` when they belong to no surface.
    ///
    /// # Errors
    ///
    /// Fails when the abilities span both surfaces, which would let one token cross the line.
    pub fn from_abilities(abilities: &[String]) -> laravel::Result<Option<Self>> {
        let mut types = Self::ALL.into_iter().filter(|kind| kind.matches(abilities));

        match (types.next(), types.next()) {
            (_, Some(_)) => Err(laravel::Error::msg("A token cannot carry both API and MCP abilities.")),
            (kind, None) => Ok(kind),
        }
    }
}
