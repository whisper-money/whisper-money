use serde::Deserialize;

/// The shapes a shareable card is drawn in (`App\Enums\CardFormat`).
// @parity enum:App\Enums\CardFormat
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardFormat {
    /// 4:5, the feed post.
    #[default]
    Feed,
    /// 9:16, the story.
    Story,
    /// The link preview, which a medal is never cut to.
    Wide,
}

impl CardFormat {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Feed => "feed",
            Self::Story => "story",
            Self::Wide => "wide",
        }
    }

    /// Width and height in pixels (`dimensions()`).
    #[must_use]
    pub const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Feed => (1080, 1350),
            Self::Story => (1080, 1920),
            Self::Wide => (1200, 675),
        }
    }

    /// The shapes a reader can share: the networks' feed and story cuts (`shareable()`).
    #[must_use]
    pub const fn is_shareable(self) -> bool {
        matches!(self, Self::Feed | Self::Story)
    }
}

/// The two skins of a shareable card (`App\Enums\CardTheme`).
// @parity enum:App\Enums\CardTheme
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CardTheme {
    #[default]
    Light,
    Dark,
}

impl CardTheme {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    #[must_use]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }
}
