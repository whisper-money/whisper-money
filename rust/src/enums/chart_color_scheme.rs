use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// The palette the charts are drawn in, stored in `user_settings.chart_color_scheme`.
// @parity enum:App\Enums\ChartColorScheme
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ChartColorScheme {
    #[default]
    Colorful,
    Neutral,
    Blue,
    Pink,
}

impl ChartColorScheme {
    /// The value the column and the frontend hold, such as `colorful`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Colorful => "colorful",
            Self::Neutral => "neutral",
            Self::Blue => "blue",
            Self::Pink => "pink",
        }
    }
}
