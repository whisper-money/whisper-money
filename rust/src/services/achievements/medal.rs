//! How a medal is struck: the metal and the shape of each tier (`AchievementRarity::metal()` and
//! `medalShape()`) and the pictogram engraved on it (`Pictograms`).
//!
//! Keep in step with `resources/js/components/achievements/medal.tsx`, which carries the same
//! tables for the screen: a shared card and the medal beside it have to be the same object.

use super::catalog::Rarity;

/// The five stops light crosses on a struck disc, plus the edge and the engraving. Colours are
/// oklch and go into the card verbatim: the Chromium that photographs it renders oklch natively.
pub struct Metal {
    pub hi: &'static str,
    pub light: &'static str,
    pub core: &'static str,
    pub shadow: &'static str,
    pub bounce: &'static str,
    pub rim: &'static str,
    pub ink: &'static str,
    /// The specular sweep's opacity, written as PHP echoes the float.
    pub sheen: &'static str,
    /// The tier whose metal crowns this one: only obsidian has one, a gold crown.
    pub bezel: Option<Rarity>,
}

/// Radii on the medal's 48-unit grid and the pictogram each tier can carry: a crown eats into the
/// face, so the glyph shrinks as the rim grows.
pub struct Shape {
    pub face: f64,
    pub glyph: f64,
    pub crown: bool,
    pub ring: bool,
}

impl Rarity {
    /// The tier's name as a reader sees it, an English source string to translate (`label()`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Common => "Common",
            Self::Uncommon => "Uncommon",
            Self::Rare => "Rare",
            Self::Epic => "Epic",
        }
    }

    /// The metal this tier is struck in (`metal()`).
    #[must_use]
    pub fn metal(self) -> Metal {
        match self {
            Self::Common => Metal {
                hi: "oklch(0.81 0.085 50)",
                light: "oklch(0.71 0.12 43)",
                core: "oklch(0.60 0.13 38)",
                shadow: "oklch(0.44 0.10 34)",
                bounce: "oklch(0.58 0.12 45)",
                rim: "oklch(0.38 0.09 34)",
                ink: "oklch(0.26 0.06 36)",
                sheen: "0.34",
                bezel: None,
            },
            Self::Uncommon => Metal {
                hi: "oklch(0.94 0.008 250)",
                light: "oklch(0.85 0.011 252)",
                core: "oklch(0.73 0.014 254)",
                shadow: "oklch(0.55 0.017 257)",
                bounce: "oklch(0.79 0.012 250)",
                rim: "oklch(0.47 0.017 256)",
                ink: "oklch(0.28 0.012 255)",
                sheen: "0.4",
                bezel: None,
            },
            Self::Rare => Metal {
                hi: "oklch(0.95 0.07 97)",
                light: "oklch(0.88 0.13 92)",
                core: "oklch(0.79 0.155 86)",
                shadow: "oklch(0.60 0.135 72)",
                bounce: "oklch(0.85 0.14 88)",
                rim: "oklch(0.51 0.12 68)",
                ink: "oklch(0.30 0.07 70)",
                sheen: "0.42",
                bezel: None,
            },
            // Obsidian is the break in the ladder: a gold crown, and the only medal whose
            // pictogram inverts.
            Self::Epic => Metal {
                hi: "oklch(0.42 0.020 262)",
                light: "oklch(0.33 0.018 264)",
                core: "oklch(0.255 0.015 266)",
                shadow: "oklch(0.165 0.012 268)",
                bounce: "oklch(0.34 0.018 262)",
                rim: "oklch(0.12 0.010 268)",
                ink: "oklch(0.87 0.12 92)",
                sheen: "0.14",
                bezel: Some(Self::Rare),
            },
        }
    }

    /// The medal's geometry (`medalShape()`).
    #[must_use]
    pub fn shape(self) -> Shape {
        let (face, glyph, crown, ring) = match self {
            Self::Common => (20.0, 21.0, false, false),
            Self::Uncommon => (18.5, 19.0, false, true),
            Self::Rare => (17.5, 16.5, true, false),
            Self::Epic => (18.0, 15.0, true, false),
        };

        Shape {
            face,
            glyph,
            crown,
            ring,
        }
    }
}

/// The pictogram inside a medal as SVG geometry, copied verbatim from `lucide-react` (same 24-unit
/// grid, same 2-unit stroke) because a card can't import the frontend's icons. An icon the map
/// doesn't know falls back to `target`, as the screen does (`Pictograms::path()`).
#[must_use]
pub fn pictogram(icon: &str) -> &'static str {
    PICTOGRAMS
        .iter()
        .find(|(name, _)| *name == icon)
        .or_else(|| PICTOGRAMS.iter().find(|(name, _)| *name == "target"))
        .map_or("", |(_, paths)| paths)
}

/// The icon names a card can draw (`Pictograms::names()`).
pub fn pictogram_names() -> impl Iterator<Item = &'static str> {
    PICTOGRAMS.iter().map(|(name, _)| *name)
}

#[rustfmt::skip]
const PICTOGRAMS: [(&str, &str); 21] = [
    ("arrow-up-right", r#"<path d="M7 7h10v10"/><path d="M7 17 17 7"/>"#),
    ("calendar-check", r#"<path d="M8 2v4"/><path d="M16 2v4"/><rect width="18" height="18" x="3" y="4" rx="2"/><path d="M3 10h18"/><path d="m9 16 2 2 4-4"/>"#),
    ("calendar-days", r#"<path d="M8 2v4"/><path d="M16 2v4"/><rect width="18" height="18" x="3" y="4" rx="2"/><path d="M3 10h18"/><path d="M8 14h.01"/><path d="M12 14h.01"/><path d="M16 14h.01"/><path d="M8 18h.01"/><path d="M12 18h.01"/><path d="M16 18h.01"/>"#),
    ("calendar-range", r#"<rect width="18" height="18" x="3" y="4" rx="2"/><path d="M16 2v4"/><path d="M3 10h18"/><path d="M8 2v4"/><path d="M17 14h-6"/><path d="M13 18H7"/><path d="M7 14h.01"/><path d="M17 18h.01"/>"#),
    ("chart-line", r#"<path d="M3 3v16a2 2 0 0 0 2 2h16"/><path d="m19 9-5 5-4-4-3 3"/>"#),
    ("circle-check", r#"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"#),
    ("coins", r#"<circle cx="8" cy="8" r="6"/><path d="M18.09 10.37A6 6 0 1 1 10.34 18"/><path d="M7 6h1v4"/><path d="m16.71 13.88.7.71-2.82 2.82"/>"#),
    ("flag", r#"<path d="M4 22V4a1 1 0 0 1 .4-.8A6 6 0 0 1 8 2c3 0 5 2 7.333 2q2 0 3.067-.8A1 1 0 0 1 20 4v10a1 1 0 0 1-.4.8A6 6 0 0 1 16 16c-3 0-5-2-8-2a6 6 0 0 0-4 1.528"/>"#),
    ("flame", r#"<path d="M12 3q1 4 4 6.5t3 5.5a1 1 0 0 1-14 0 5 5 0 0 1 1-3 1 1 0 0 0 5 0c0-2-1.5-3-1.5-5q0-2 2.5-4"/>"#),
    ("landmark", r#"<path d="M10 18v-7"/><path d="M11.12 2.198a2 2 0 0 1 1.76.006l7.866 3.847c.476.233.31.949-.22.949H3.474c-.53 0-.695-.716-.22-.949z"/><path d="M14 18v-7"/><path d="M18 18v-7"/><path d="M3 22h18"/><path d="M6 18v-7"/>"#),
    ("layers", r#"<path d="M13 13.74a2 2 0 0 1-2 0L2.5 8.87a1 1 0 0 1 0-1.74L11 2.26a2 2 0 0 1 2 0l8.5 4.87a1 1 0 0 1 0 1.74z"/><path d="m20 14.285 1.5.845a1 1 0 0 1 0 1.74L13 21.74a2 2 0 0 1-2 0l-8.5-4.87a1 1 0 0 1 0-1.74l1.5-.845"/>"#),
    ("link", r#"<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>"#),
    ("percent", r#"<line x1="19" x2="5" y1="5" y2="19"/><circle cx="6.5" cy="6.5" r="2.5"/><circle cx="17.5" cy="17.5" r="2.5"/>"#),
    ("piggy-bank", r#"<path d="M11 17h3v2a1 1 0 0 0 1 1h2a1 1 0 0 0 1-1v-3a3.16 3.16 0 0 0 2-2h1a1 1 0 0 0 1-1v-2a1 1 0 0 0-1-1h-1a5 5 0 0 0-2-4V3a4 4 0 0 0-3.2 1.6l-.3.4H11a6 6 0 0 0-6 6v1a5 5 0 0 0 2 4v3a1 1 0 0 0 1 1h2a1 1 0 0 0 1-1z"/><path d="M16 10h.01"/><path d="M2 8v1a2 2 0 0 0 2 2h1"/>"#),
    ("plus", r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#),
    ("receipt", r#"<path d="M4 2v20l2-1 2 1 2-1 2 1 2-1 2 1 2-1 2 1V2l-2 1-2-1-2 1-2-1-2 1-2-1-2 1Z"/><path d="M16 8h-6a2 2 0 1 0 0 4h4a2 2 0 1 1 0 4H8"/><path d="M12 17.5v-11"/>"#),
    ("shield-check", r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/>"#),
    ("tags", r#"<path d="M13.172 2a2 2 0 0 1 1.414.586l6.71 6.71a2.4 2.4 0 0 1 0 3.408l-4.592 4.592a2.4 2.4 0 0 1-3.408 0l-6.71-6.71A2 2 0 0 1 6 9.172V3a1 1 0 0 1 1-1z"/><path d="M2 7v6.172a2 2 0 0 0 .586 1.414l6.71 6.71a2.4 2.4 0 0 0 3.191.193"/><circle cx="10.5" cy="6.5" r=".5" fill="currentColor"/>"#),
    ("target", r#"<circle cx="12" cy="12" r="10"/><circle cx="12" cy="12" r="6"/><circle cx="12" cy="12" r="2"/>"#),
    ("trending-up", r#"<path d="M16 7h6v6"/><path d="m22 7-8.5 8.5-5-5L2 17"/>"#),
    ("zap", r#"<path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/>"#),
];
