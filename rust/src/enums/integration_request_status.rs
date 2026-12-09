use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Where a requested integration stands, stored in `integration_requests.status`.
// @parity enum:App\Enums\IntegrationRequestStatus
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationRequestStatus {
    #[default]
    Pending,
    Approved,
    InProgress,
    Rejected,
    NotDoable,
    Done,
}

impl IntegrationRequestStatus {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Approved => "Approved",
            Self::InProgress => "In progress",
            Self::Rejected => "Rejected",
            Self::NotDoable => "Not doable",
            Self::Done => "Done",
        }
    }

    /// Whether the admin must say why when setting it.
    #[must_use]
    pub const fn requires_comment(self) -> bool {
        matches!(self, Self::NotDoable)
    }

    /// Whether the admin's comment is kept with it; other statuses clear it.
    #[must_use]
    pub const fn keeps_comment(self) -> bool {
        matches!(self, Self::NotDoable | Self::InProgress)
    }
}
