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
    pub const ALL: [Self; 6] = [
        Self::Pending,
        Self::Approved,
        Self::InProgress,
        Self::Rejected,
        Self::NotDoable,
        Self::Done,
    ];

    /// The value stored in the column.
    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::InProgress => "in_progress",
            Self::Rejected => "rejected",
            Self::NotDoable => "not_doable",
            Self::Done => "done",
        }
    }

    /// `tryFrom()`: the status a value names, if any.
    #[must_use]
    pub fn try_from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.value() == value)
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_is_the_stored_one() {
        for status in IntegrationRequestStatus::ALL {
            assert_eq!(serde_json::to_value(status).unwrap(), status.value());
            assert_eq!(IntegrationRequestStatus::try_from_value(status.value()), Some(status));
        }
    }
}
