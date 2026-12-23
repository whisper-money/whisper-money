//! The tools the server offers.

mod listings;

use super::tool::Tool;

/// In the order `WhisperMoneyServer` lists them. The tools missing here are still PHP's alone.
pub const ALL: [&Tool; 6] = [
    &listings::ACCOUNTS,
    &listings::CATEGORIES,
    &listings::LABELS,
    &listings::AUTOMATION_RULES,
    &listings::SPACES,
    &listings::ACHIEVEMENTS,
];
