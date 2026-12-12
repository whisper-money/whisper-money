//! One medal as a shareable PNG (`CardRenderer` and `CardPresenter` over the
//! `cards.achievement` view).
//!
//! Drawn on demand and cached on the private disk: a medal card writes the reader's amount by
//! default, so it must never sit where the web serves files unauthenticated. The HTML is the
//! view's output byte for byte, photographed by the same script and browser as PHP's.

use laravel::str::Uuid;
use laravel::time::civil::Date;
use md5::{Digest, Md5};
use serde_json::Value;

use super::catalog::{Definition, Figure, Rarity, TRACKS};
use super::medal::{Metal, pictogram};
use super::progress::milestone;
use crate::enums::{CardFormat, CardTheme};
use crate::locale::Translations;
use crate::mail::markdown::escape as e;
use crate::services::cards::{self, Page};
use crate::support::dates::month_and_year;
use crate::support::figures;
use crate::support::money::{php_float_string, php_round};

/// Not `public`: see the note above. Nothing here needs a URL of its own (`CardRenderer::DISK`).
pub const DISK: &str = "local";

/// Bumped when the drawing or the layout changes, so a redesign can't serve yesterday's picture.
const DESIGN: &str = "v1";

/// What one card is drawn for.
pub struct Card<'a> {
    /// The reader, whose folder the picture is kept in.
    pub user_id: Uuid,
    /// The day the medal was earned, written as its month.
    pub achieved_on: Date,
    pub definition: &'a Definition,
    /// The currency the reader's medals are measured in.
    pub currency: &'a str,
    /// The app language, which writes the copy and the month.
    pub language: &'a str,
    /// The reader's region, which writes the figure.
    pub format_locale: &'a str,
    pub format: CardFormat,
    pub theme: CardTheme,
    /// Whether a money medal writes its amount: the reader's choice in the share dialog.
    pub amount: bool,
    /// Whether the footer carries the Standard member badge.
    pub pro: bool,
}

impl Card<'_> {
    /// The PNG's path on [`DISK`], drawing it first when it isn't there yet (`CardRenderer::path()`).
    ///
    /// # Errors
    ///
    /// Fails when the disk can't be read or the browser doesn't draw the card.
    pub async fn path(&self) -> laravel::Result<String> {
        let path = self.path_on_disk();

        if !laravel::storage::disk(DISK)?.exists(&path).await? {
            let (width, height) = self.format.dimensions();
            cards::shoot(vec![Page::new(DISK, path.clone(), &self.html(), width, height)?]).await?;
        }

        Ok(path)
    }

    /// The name the picture is saved under when the reader downloads it.
    #[must_use]
    pub fn filename(&self) -> String {
        format!(
            "whisper-money-{}-{}-{}.png",
            self.definition.key.replace('.', "-"),
            self.format.as_str(),
            self.theme.as_str()
        )
    }

    /// Everything that changes the picture is in the key: shape, skin, language, region, whether
    /// the amount is on it and the badge (`CardRenderer::pathFor()`).
    fn path_on_disk(&self) -> String {
        let plain = if self.amount { "" } else { "-plain" };
        let badge = if self.pro { "-standard" } else { "" };

        format!(
            "achievements/{DESIGN}/{}/{}-{}-{}-{}-{}{plain}{badge}.png",
            self.user_id,
            self.definition.key,
            self.format.as_str(),
            self.theme.as_str(),
            self.language,
            self.format_locale,
        )
    }

    /// The card as the `cards.achievement` view renders it.
    #[must_use]
    pub fn html(&self) -> String {
        let lines = Translations::of(self.language);
        let rarity = self.definition.rarity;
        let metal = rarity.metal();
        let edge = metal.bezel.map(Rarity::metal);
        let edge = edge.as_ref().unwrap_or(&metal);
        let dark = self.theme.is_dark();
        let story = self.format == CardFormat::Story;
        let (width, height) = self.format.dimensions();
        let (ink, muted, soft, rule) = if dark {
            ("#fafafa", "#71717a", "#a1a1aa", "#3f3f46")
        } else {
            ("#18181b", "#a1a1aa", "#52525b", "#e4e4e7")
        };
        let medal_size = if story { 600 } else { 400 };
        let track = TRACKS
            .iter()
            .find(|(key, _)| *key == self.definition.track)
            .map_or_else(|| self.definition.track.to_owned(), |(_, label)| lines.get(label));
        let name = lines.get(self.definition.name);
        let tier_colour = if dark { edge.light } else { edge.rim };
        let when = month_and_year(self.achieved_on, self.language);
        let figure = self
            .figure(&lines)
            .map(|figure| format!("                            <p class=\"figure\">{}</p>\n", e(&figure)))
            .unwrap_or_default();
        let badge = if self.pro {
            format!(
                "                    <span class=\"badge mono\">\n                {}\n                {}\n            </span>\n        \n",
                sparkle(if dark { "#18181b" } else { "#ffffff" }),
                e(&lines.get("Standard member")),
            )
        } else {
            "                    <span></span>\n        \n".to_owned()
        };

        // The name is one or two lines and must not leave its column: bounded by the room.
        let column = f64::from(width - 84 * 2);
        #[allow(clippy::cast_precision_loss, reason = "a name's length")]
        let name_fit = column / (name.chars().count() as f64 * 0.46).max(1.0);
        let name_px = php_float_string(php_round(name_fit.min(76.0)));

        format!(
            r#"<!doctype html>
<html lang="{lang}">
<head>
    <meta charset="utf-8">
    <link rel="preconnect" href="https://fonts.googleapis.com">
    <link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>
    <link rel="stylesheet"
          href="https://fonts.googleapis.com/css2?family=IBM+Plex+Sans:wght@400;500;600;700&family=IBM+Plex+Mono:wght@500;600&display=swap">
    <style>
        * {{ box-sizing: border-box; }}
        html, body {{ margin: 0; padding: 0; }}
        .card {{
            width: {width}px;
            height: {height}px;
            padding: 84px;
            background: {background};
            color: {ink};
            display: flex;
            flex-direction: column;
            justify-content: space-between;
            font-family: 'IBM Plex Sans', -apple-system, 'Segoe UI', Helvetica, Arial, sans-serif;
            font-variant-numeric: tabular-nums;
        }}
        .mono {{ font-family: 'IBM Plex Mono', ui-monospace, Menlo, monospace; }}
        .top {{ display: flex; align-items: baseline; justify-content: space-between; gap: 24px; }}
        .eyebrow {{
            font-size: 26px;
            font-weight: 600;
            letter-spacing: 0.16em;
            text-transform: uppercase;
            color: {muted};
        }}
        /* The block sits against the footer rather than floating in the middle
           of the column: centred, it left a pocket of dead air above AND below,
           and two accidental gaps read as a mistake where one deliberate one
           reads as space. The story card is tall enough to centre instead — at
           1920 an anchored block strands nine hundred pixels of background. */
        .body {{ display: flex; flex-direction: column; flex-grow: 1; justify-content: flex-end; gap: 52px; }}
        .figure {{
            margin: 0 0 18px;
            font-size: 104px;
            line-height: 0.88;
            font-weight: 700;
            letter-spacing: -0.045em;
        }}
        .name {{
            margin: 0;
            line-height: 1.08;
            font-weight: 600;
            letter-spacing: -0.03em;
            text-wrap: pretty;
        }}
        .tier {{
            display: inline-flex;
            align-items: center;
            margin-top: 30px;
            gap: 16px;
            font-size: 27px;
            font-weight: 600;
            letter-spacing: 0.16em;
            text-transform: uppercase;
        }}
        .tier-rule {{ width: 46px; height: 3px; border-radius: 999px; }}
        .when {{ margin: 0; font-size: 34px; font-weight: 500; color: {soft}; }}
        .foot {{
            display: flex;
            align-items: center;
            justify-content: space-between;
            gap: 24px;
            margin-top: 46px;
            padding-top: 40px;
            border-top: 2px solid {rule};
        }}
        .badge {{
            display: inline-flex;
            align-items: center;
            gap: 12px;
            background: {badge_background};
            color: {badge_ink};
            border-radius: 999px;
            padding: 13px 24px 13px 20px;
            font-size: 23px;
            font-weight: 600;
            letter-spacing: 0.14em;
            text-transform: uppercase;
        }}
        .lockup {{ display: flex; align-items: center; gap: 15px; }}
        .lockup span {{ font-size: 38px; font-weight: 600; letter-spacing: -0.02em; }}
{story}            </style>
</head>
<body>
<div class="card">

    <div class="top">
        <span class="eyebrow mono">{track}</span>
        <span class="eyebrow mono">{when}</span>
    </div>

    <div class="body">
        {medal}
        <div>
{figure}                        <p class="name" style="font-size: {name_px}px">{name}</p>

            <span class="tier mono" style="color: {tier_colour}">
                <span class="tier-rule" style="background: {tier_colour}"></span>
                {tier}
            </span>
        </div>
    </div>

    <div class="foot">
{badge}        <span class="lockup">
            <svg width="42" height="42" viewBox="0 0 24 24" fill="none" stroke="{ink}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 7h.01"/><path d="M3.4 18H12a8 8 0 0 0 8-8V7a4 4 0 0 0-7.28-2.3L2 20"/><path d="m20 7 2 .5-2 .5"/><path d="M10 18v3"/><path d="M14 17.75V21"/><path d="M7 18a6 6 0 0 0 3.84-10.61"/></svg>
            <span class="mono">whisper.money</span>
        </span>
    </div>

</div>
</body>
</html>
"#,
            lang = self.language.replace('_', "-"),
            background = if dark { "#18181b" } else { "#ffffff" },
            badge_background = if dark { "#fafafa" } else { "#18181b" },
            badge_ink = if dark { "#18181b" } else { "#ffffff" },
            story = if story {
                "                    .body { justify-content: center; gap: 64px; }\n"
            } else {
                ""
            },
            track = e(&track),
            when = e(&when),
            medal = medal(rarity, pictogram(self.definition.icon), medal_size),
            name = e(&name),
            tier = e(&lines.get(rarity.label())),
        )
    }

    /// The milestone as it is written on the card, or `None` when there is nothing to write: an
    /// event has no number, and a money medal whose reader kept the amount out has none either
    /// (`CardPresenter::figure()`).
    fn figure(&self, lines: &Translations) -> Option<String> {
        let milestone = milestone(self.definition, self.currency)?;
        let value = milestone["value"].as_i64().unwrap_or(0);
        let locale = self.format_locale;
        let count = |singular_or_plural: &str| {
            let line = lines.get(singular_or_plural);
            let (one, many) = line.split_once('|').unwrap_or((&line, &line));
            let chosen = if value == 1 { one } else { many };

            chosen.replace(":count", &figures::count(value, locale))
        };

        match figure_type(self.definition, &milestone) {
            Figure::Money => milestone["currency"]
                .as_str()
                .filter(|_| self.amount)
                .map(|currency| figures::money_in(value.max(0), currency, locale, Some(0))),
            #[allow(clippy::cast_precision_loss, reason = "a catalog threshold")]
            Figure::Percent => Some(figures::percent(value as f64, locale, false, 0)),
            Figure::Months => Some(count(":count month|:count months")),
            Figure::Weeks => Some(count(":count week|:count weeks")),
            Figure::Days => Some(count(":count day|:count days")),
            Figure::Count | Figure::None => Some(figures::count(value, locale)),
        }
    }
}

/// The kind of figure a milestone carries, as `Presenter::milestone()` typed it.
fn figure_type(definition: &Definition, milestone: &Value) -> Figure {
    if milestone["type"] == "money" {
        Figure::Money
    } else {
        definition.figure
    }
}

/// The medal struck at `size` pixels (the `cards.partials.medal` view).
fn medal(rarity: Rarity, glyph: &str, size: u32) -> String {
    let metal = rarity.metal();
    let shape = rarity.shape();
    let bezel = metal.bezel.map(Rarity::metal);
    let id = format!(
        "m{}",
        &hex::encode(Md5::digest(format!("{}{size}{glyph}", rarity.as_str())))[..8]
    );
    let face = shape.face;
    let glyph_px = shape.glyph / 48.0 * f64::from(size);
    let offset = (glyph_px / 26.0).max(0.4);
    let lit = if bezel.is_some() {
        "rgba(0,0,0,0.55)"
    } else {
        "rgba(255,255,255,0.62)"
    };
    let crown = crown_points();
    let mut svg = String::new();

    svg.push_str(&format!(
        "<span style=\"position: relative; display: inline-flex; width: {size}px; height: {size}px\">\n    <svg viewBox=\"0 0 48 48\" width=\"{size}\" height=\"{size}\" style=\"display: block\">\n        <defs>\n            "
    ));
    // Blade keeps a directive's indentation and swallows its newline, and the output carries both.
    for (key, stops) in [("", Some(&metal)), ("z", bezel.as_ref())] {
        svg.push_str(&" ".repeat(16));
        if let Some(stops) = stops {
            svg.push_str(&gradient(&id, key, stops));
            svg.push_str(&" ".repeat(16));
        }
        svg.push_str(&" ".repeat(12));
    }
    svg.push_str(&format!(
        r##"            <linearGradient id="{id}-bevel" x1="0.2" y1="0" x2="0.78" y2="1">
                <stop offset="0" stop-color="#fff" stop-opacity="0.6"/>
                <stop offset="0.4" stop-color="#fff" stop-opacity="0"/>
                <stop offset="0.62" stop-color="#000" stop-opacity="0"/>
                <stop offset="1" stop-color="#000" stop-opacity="0.34"/>
            </linearGradient>
            <radialGradient id="{id}-sheen" cx="0.5" cy="0.5" r="0.5">
                <stop offset="0" stop-color="#fff" stop-opacity="{sheen}"/>
                <stop offset="1" stop-color="#fff" stop-opacity="0"/>
            </radialGradient>
            <clipPath id="{id}-clip">
                <circle cx="24" cy="24" r="{face}"/>
            </clipPath>
        </defs>

        "##,
        sheen = metal.sheen,
        face = php_float_string(face),
    ));
    if shape.crown {
        let crown_face = if bezel.is_some() { "z" } else { "" };
        let crown_rim = bezel.as_ref().unwrap_or(&metal).rim;
        svg.push_str(&format!(
            "            <polygon points=\"{crown}\" fill=\"url(#{id}{crown_face}-face)\"/>\n            <polygon points=\"{crown}\" fill=\"none\" stroke=\"{crown_rim}\" stroke-opacity=\"0.45\" stroke-width=\"0.75\"/>\n        "
        ));
    }
    svg.push_str("\n        ");
    if shape.ring {
        svg.push_str(&format!(
            "            <circle cx=\"24\" cy=\"24\" r=\"22.25\" fill=\"none\" stroke=\"url(#{id}-face)\" stroke-width=\"1.5\"/>\n            <circle cx=\"24\" cy=\"24\" r=\"22.25\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.35\" stroke-width=\"0.5\"/>\n        ",
            metal.rim
        ));
    }
    svg.push_str(&format!(
        r#"
        <circle cx="24" cy="24" r="{face}" fill="url(#{id}-face)"/>

        <g clip-path="url(#{id}-clip)">
            <ellipse cx="18.5" cy="16.5" rx="13" ry="8.5" fill="url(#{id}-sheen)" transform="rotate(-32 18.5 16.5)"/>
        </g>

        <circle cx="24" cy="24" r="{bevel}" fill="none" stroke="url(#{id}-bevel)" stroke-width="1.5"/>
        <circle cx="24" cy="24" r="{rim}" fill="none" stroke="{rim_colour}" stroke-opacity="0.5" stroke-width="0.7"/>

        "#,
        face = php_float_string(face),
        bevel = php_float_string(face - 0.75),
        rim = php_float_string(face - 0.35),
        rim_colour = metal.rim,
    ));
    if let Some(bezel) = &bezel {
        svg.push_str(&format!(
            "            <circle cx=\"24\" cy=\"24\" r=\"{}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.8\" stroke-width=\"0.9\"/>\n        ",
            php_float_string(face - 2.6),
            bezel.core
        ));
    }
    svg.push_str("    </svg>\n\n    ");
    let glyph_size = php_float_string(glyph_px);
    for (stroke, dy) in [(lit, php_float_string(offset)), (metal.ink, "0".to_owned())] {
        svg.push_str(&format!(
            "        <svg viewBox=\"0 0 24 24\" width=\"{glyph_size}\" height=\"{glyph_size}\"\n             fill=\"none\" stroke=\"{stroke}\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"\n             style=\"position: absolute; top: 50%; left: 50%; translate: -50% calc(-50% + {dy}px)\">{glyph}</svg>\n    "
        ));
    }
    svg.push_str("</span>\n");

    svg
}

fn gradient(id: &str, key: &str, stops: &Metal) -> String {
    format!(
        r#"                    <linearGradient id="{id}{key}-face" x1="0.12" y1="0" x2="0.82" y2="1">
                        <stop offset="0" stop-color="{}"/>
                        <stop offset="0.28" stop-color="{}"/>
                        <stop offset="0.52" stop-color="{}"/>
                        <stop offset="0.78" stop-color="{}"/>
                        <stop offset="1" stop-color="{}"/>
                    </linearGradient>
"#,
        stops.hi, stops.light, stops.core, stops.shadow, stops.bounce
    )
}

/// The crown's 36 points on the 48-unit grid, alternating between two radii.
fn crown_points() -> String {
    (0..36)
        .map(|index| {
            let angle = std::f64::consts::PI * f64::from(index) / 18.0 - std::f64::consts::FRAC_PI_2;
            let radius = if index % 2 == 0 { 23.5 } else { 20.5 };

            format!("{:.2},{:.2}", 24.0 + radius * angle.cos(), 24.0 + radius * angle.sin())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn sparkle(colour: &str) -> String {
    format!(
        r#"<svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="{colour}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z"/></svg>"#
    )
}
