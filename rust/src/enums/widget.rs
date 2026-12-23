//! The dashboard widget enums: what a widget is (`SystemWidget`), its size on the grid
//! (`WidgetWidth`, `WidgetHeight`), what is drawn around it (`WidgetFrame`) and where it was
//! written (`WidgetOrigin`).

use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// The widgets the app ships with, mirroring `SYSTEM_WIDGETS` in
/// `resources/js/components/dashboard/widgets/registry.ts`. The values are stored on
/// `dashboard_widgets.system_widget`: renaming one orphans it on every saved dashboard.
// @parity enum:App\Enums\SystemWidget
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "kebab-case")]
pub enum SystemWidget {
    NetWorth,
    AccountBalances,
    MonthlySavings,
    TopCategories,
    TopLabels,
    Cashflow,
}

impl SystemWidget {
    /// Every case, in the PHP enum's order.
    pub const ALL: [Self; 6] = [
        Self::NetWorth,
        Self::AccountBalances,
        Self::MonthlySavings,
        Self::TopCategories,
        Self::TopLabels,
        Self::Cashflow,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NetWorth => "net-worth",
            Self::AccountBalances => "account-balances",
            Self::MonthlySavings => "monthly-savings",
            Self::TopCategories => "top-categories",
            Self::TopLabels => "top-labels",
            Self::Cashflow => "cashflow",
        }
    }

    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|widget| widget.as_str() == value)
    }

    #[must_use]
    pub const fn default_size(self) -> (WidgetWidth, WidgetHeight) {
        match self {
            Self::NetWorth | Self::AccountBalances | Self::TopCategories => (WidgetWidth::Full, WidgetHeight::Large),
            Self::MonthlySavings | Self::TopLabels | Self::Cashflow => (WidgetWidth::Full, WidgetHeight::Medium),
        }
    }

    #[must_use]
    pub const fn allowed_widths(self) -> &'static [WidgetWidth] {
        match self {
            Self::MonthlySavings => &WidgetWidth::ALL,
            _ => &[WidgetWidth::Half, WidgetWidth::Full],
        }
    }

    #[must_use]
    pub const fn allowed_heights(self) -> &'static [WidgetHeight] {
        match self {
            Self::Cashflow => &[WidgetHeight::Medium],
            _ => &WidgetHeight::FIXED,
        }
    }

    #[must_use]
    pub fn allows_size(self, width: WidgetWidth, height: WidgetHeight) -> bool {
        self.allowed_widths().contains(&width) && self.allowed_heights().contains(&height)
    }
}

/// The fraction of a dashboard row a widget spans, on a 12-column grid.
// @parity enum:App\Enums\WidgetWidth
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
pub enum WidgetWidth {
    #[serde(rename = "1/3")]
    OneThird,
    #[serde(rename = "1/2")]
    Half,
    #[serde(rename = "1/1")]
    Full,
}

impl WidgetWidth {
    pub const ALL: [Self; 3] = [Self::OneThird, Self::Half, Self::Full];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OneThird => "1/3",
            Self::Half => "1/2",
            Self::Full => "1/1",
        }
    }

    /// The width a manifest writes, such as `1/2`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|width| width.as_str() == value)
    }
}

/// A widget's height on a dashboard: `m` and `l` are fixed, `a` takes the height of its content.
// @parity enum:App\Enums\WidgetHeight
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
pub enum WidgetHeight {
    #[serde(rename = "m")]
    Medium,
    #[serde(rename = "l")]
    Large,
    #[serde(rename = "a")]
    Auto,
}

impl WidgetHeight {
    pub const ALL: [Self; 3] = [Self::Medium, Self::Large, Self::Auto];

    /// The fixed heights, the only ones the system widgets admit.
    pub const FIXED: [Self; 2] = [Self::Medium, Self::Large];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Medium => "m",
            Self::Large => "l",
            Self::Auto => "a",
        }
    }

    /// The height a manifest writes, such as `m`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|height| height.as_str() == value)
    }
}

/// What the dashboard draws around a user widget: its card, or nothing.
// @parity enum:App\Enums\WidgetFrame
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum WidgetFrame {
    #[default]
    Card,
    None,
}

impl WidgetFrame {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::None => "none",
        }
    }
}

/// Where a user widget, one of its revisions or a dashboard was written: the web app or MCP.
// @parity enum:App\Enums\WidgetOrigin
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum WidgetOrigin {
    Web,
    Mcp,
}

impl WidgetOrigin {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Mcp => "mcp",
        }
    }
}
