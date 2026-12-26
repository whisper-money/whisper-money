use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// The main monthly expenses someone with no file at hand can type in during onboarding, each one
/// stored as an estimated transaction under the default category it belongs to.
// @parity enum:App\Enums\QuickExpense
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum QuickExpense {
    Rent,
    Mortgage,
    Groceries,
    Utilities,
    Subscriptions,
    Transport,
    EatingOut,
    Insurance,
}

impl QuickExpense {
    pub const ALL: [Self; 8] = [
        Self::Rent,
        Self::Mortgage,
        Self::Groceries,
        Self::Utilities,
        Self::Subscriptions,
        Self::Transport,
        Self::EatingOut,
        Self::Insurance,
    ];

    /// The transaction's description, as an English source string to translate.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Rent => "Rent",
            Self::Mortgage => "Mortgage",
            Self::Groceries => "Groceries",
            Self::Utilities => "Utilities",
            Self::Subscriptions => "Subscriptions",
            Self::Transport => "Transport",
            Self::EatingOut => "Eating out",
            Self::Insurance => "Insurance",
        }
    }

    /// Every name its default category may carry, in the order PHP tries them: each canonical
    /// English name (the current one, then the one it was seeded under before a rename) crossed
    /// with the languages a default category may have been seeded in (`en`, `es`, `fr`, where only
    /// `es` translates), duplicates dropped. `defaultCategoryNames()` crossed with
    /// `CreateDefaultCategories::localizedCategoryName()`.
    #[must_use]
    pub const fn category_names(self) -> &'static [&'static str] {
        match self {
            Self::Rent => &[
                "Rent and maintenance",
                "Alquiler y mantenimiento",
                "Rent and maintanence",
            ],
            Self::Mortgage => &["Mortgage", "Hipoteca"],
            Self::Groceries => &["Groceries", "Supermercado"],
            Self::Utilities => &["Utility services", "Servicios del hogar"],
            Self::Subscriptions => &["Online services", "Servicios en línea"],
            Self::Transport => &["Transportation", "Transporte"],
            Self::EatingOut => &["Cafes, restaurants, bars", "Cafeterías, restaurantes, bares"],
            Self::Insurance => &["Insurance", "Seguros"],
        }
    }

    /// Every case's category names, for the one query that looks them all up.
    pub fn all_category_names() -> impl Iterator<Item = &'static str> {
        Self::ALL
            .into_iter()
            .flat_map(|expense| expense.category_names().iter().copied())
    }
}
