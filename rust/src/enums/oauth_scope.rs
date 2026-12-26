use super::{OAuthApprovalRefusal, PlanFeature};
use crate::config::accounts::Accounts;
use crate::http::handlers::translate;
use crate::models::User;

/// The OAuth scopes Passport hands out, one per surface: `mcp:use` opens `/mcp/oauth`, `api:use`
/// opens `/api/v1`. PHP's `description()` only fills Passport's registry of scopes, which nothing shows.
// @parity enum:App\Enums\OAuthScope
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthScope {
    Mcp,
    Api,
}

impl OAuthScope {
    pub const ALL: [Self; 2] = [Self::Mcp, Self::Api];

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

    /// Whether the requested scopes span more than one surface.
    #[must_use]
    pub fn spans_surfaces(requested: &[String]) -> bool {
        Self::ALL
            .into_iter()
            .all(|scope| requested.iter().any(|id| id == scope.value()))
    }

    /// The surface an authorization request is for: MCP unless it asks for the API.
    #[must_use]
    pub fn from_requested(requested: &[String]) -> Self {
        if requested.iter().any(|id| id == Self::Api.value()) {
            Self::Api
        } else {
            Self::Mcp
        }
    }

    /// Why the user may not approve a request for this scope, or none when they may: the gate of
    /// `/api/v1`. MCP connections aren't gated here; each tool checks the plan.
    ///
    /// # Errors
    ///
    /// Fails when the user's plan can't be read.
    pub async fn approval_refusal_for(self, user: &User) -> laravel::Result<Option<OAuthApprovalRefusal>> {
        if self != Self::Api {
            return Ok(None);
        }
        if user.is_restricted_shared_account(&Accounts::current().await?) {
            return Ok(Some(OAuthApprovalRefusal::SharedAccount));
        }

        Ok((!user.can_use_feature(PlanFeature::ApiAccess).await?).then_some(OAuthApprovalRefusal::PlanRequired))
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
