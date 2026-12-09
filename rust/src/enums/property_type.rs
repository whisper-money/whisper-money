use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// What kind of property a real estate account is, stored in `real_estate_details.property_type`.
// @parity enum:App\Enums\PropertyType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    Residential,
    Commercial,
    Land,
    Vacation,
    Other,
}

impl PropertyType {
    pub const ALL: [Self; 5] = [
        Self::Residential,
        Self::Commercial,
        Self::Land,
        Self::Vacation,
        Self::Other,
    ];
}
