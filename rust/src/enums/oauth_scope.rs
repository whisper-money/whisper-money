use crate::http::handlers::translate;

/// The OAuth scopes Passport hands out, one per surface: `mcp:use` opens `/mcp/oauth`, `api:use`
/// opens `/api/v1`.
// @parity enum:App\Enums\OAuthScope partial
// Partial: registering the scopes, the consent screen's checks (`spansSurfaces`, `fromRequested`,
// `approvalRefusalFor`) and `description()` wait for the OAuth server (D8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthScope {
    Mcp,
    Api,
}

impl OAuthScope {
    const ALL: [Self; 2] = [Self::Mcp, Self::Api];

    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Mcp => "mcp:use",
            Self::Api => "api:use",
        }
    }

    #[must_use]
    pub fn try_from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| scope.value() == value)
    }

    /// The scope's name as the settings screens show it.
    #[must_use]
    pub fn label(self) -> String {
        translate(match self {
            Self::Mcp => "AI Connector",
            Self::Api => "API",
        })
    }
}
