use crate::http::handlers::translate;

/// Why a user may not approve an OAuth request. The consent screen shows the reason instead of the
/// approve button, and an approval posted anyway is refused.
// @parity enum:App\Enums\OAuthApprovalRefusal
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OAuthApprovalRefusal {
    SharedAccount,
    PlanRequired,
}

impl OAuthApprovalRefusal {
    #[must_use]
    pub fn title(self) -> String {
        translate(match self {
            Self::SharedAccount => "This account cannot connect apps to the API",
            Self::PlanRequired => "The API is available on a paid plan",
        })
    }

    #[must_use]
    pub fn message(self) -> String {
        translate(match self {
            Self::SharedAccount => "Shared demo and press accounts cannot use the Whisper Money API.",
            Self::PlanRequired => "Upgrade your plan to connect apps to your account, then come back and try again.",
        })
    }
}
