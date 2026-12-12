use laravel::time::{Timestamp, ToSpan};

/// How long a personal API token lives, picked when it is created. Stored as Sanctum's
/// `expires_at`; `Never` leaves it null.
// @parity enum:App\Enums\ApiTokenExpiry
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApiTokenExpiry {
    ThirtyDays,
    NinetyDays,
    OneYear,
    Never,
}

impl ApiTokenExpiry {
    pub const DEFAULT: Self = Self::NinetyDays;

    pub const VALUES: [&str; 4] = ["30_days", "90_days", "1_year", "never"];

    #[must_use]
    pub fn try_from_value(value: &str) -> Option<Self> {
        match value {
            "30_days" => Some(Self::ThirtyDays),
            "90_days" => Some(Self::NinetyDays),
            "1_year" => Some(Self::OneYear),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    #[must_use]
    pub fn expires_at(self) -> Option<Timestamp> {
        let now = laravel::now();

        match self {
            Self::ThirtyDays => Some(now.saturating_add(30.days()).timestamp()),
            Self::NinetyDays => Some(now.saturating_add(90.days()).timestamp()),
            Self::OneYear => Some(now.saturating_add(1.year()).timestamp()),
            Self::Never => None,
        }
    }
}
