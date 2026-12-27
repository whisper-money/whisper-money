//! A month's shareable cards as PNGs (`CardRenderer` and `CardPresenter` over the
//! `cards.monthly-summary` view).
//!
//! Every card carries percentages, counts and month names, never an amount, so the pictures sit on
//! the public disk where the email and the shared page can link to them. The HTML is the view's
//! output byte for byte, photographed by the same script and browser as PHP's, and the cache key is
//! PHP's, so both backends share the files.

use laravel::storage;
use laravel::time::civil::Date;
use serde_json::Value;

use super::{as_bool, as_float, as_int, as_text, card_picker};
use crate::enums::{CardFormat, CardTheme, MonthlySummaryCard};
use crate::locale::Translations;
use crate::mail::markdown::escape as e;
use crate::models::{MonthlySummary, figure};
use crate::services::cards::{self, Page};
use crate::support::dates::{month_and_year, month_name, short_month_and_year};
use crate::support::figures;
use crate::support::money::{php_float_string, php_round, php_round_to};

/// Where the cards are kept: they hold nothing private, and the email links to them.
pub const DISK: &str = "public";

/// The spending split's shades in ranking order, flipped for the dark skin: on a dark card the
/// light ramp's first block is the background colour.
const LIGHT_SHADES: [&str; 4] = ["#18181b", "#52525b", "#a1a1aa", "#e4e4e7"];
const DARK_SHADES: [&str; 4] = ["#fafafa", "#d4d4d8", "#71717a", "#3f3f46"];

/// The width the net worth line is drawn into.
const LINE_VIEW_WIDTH: f64 = 900.0;

/// What one card is drawn for.
#[derive(Clone, Copy)]
pub struct Card<'a> {
    pub summary: &'a MonthlySummary,
    /// Which of the month's cards.
    pub kind: MonthlySummaryCard,
    pub format: CardFormat,
    pub theme: CardTheme,
    /// The app language: it writes the copy, the figures and the month, and is part of the key.
    pub language: &'a str,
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

        if !storage::disk(DISK)?.exists(&path).await? {
            cards::shoot(vec![self.page(path.clone())?]).await?;
        }

        Ok(path)
    }

    /// The picture's absolute URL, which the email and the shared page reference (`url()`).
    ///
    /// # Errors
    ///
    /// Fails as [`Self::path`] does.
    pub async fn url(&self) -> laravel::Result<String> {
        let path = self.path().await?;

        storage::disk(DISK)?.url(&path).await
    }

    /// The name the picture is saved under when the reader downloads it.
    #[must_use]
    pub fn filename(&self) -> String {
        format!(
            "whisper-money-{}-{}-{}-{}.png",
            self.summary.period,
            self.kind.as_str(),
            self.format.as_str(),
            self.theme.as_str()
        )
    }

    /// Everything that changes the picture is in the key: kind, shape, skin, language and the badge,
    /// whose `-standard` suffix names its wording (`pathFor()`).
    fn path_on_disk(&self) -> String {
        let badge = if self.pro { "-standard" } else { "" };

        format!(
            "{}/{}-{}-{}-{}{badge}.png",
            directory(&self.summary.id.to_string()),
            self.kind.as_str(),
            self.format.as_str(),
            self.theme.as_str(),
            self.language,
        )
    }

    fn page(&self, path: String) -> laravel::Result<Page> {
        let (width, height) = self.format.dimensions();

        Page::new(DISK, path, &self.html()?, width, height)
    }

    /// The card as the `cards.monthly-summary` view renders it. Only the feed and story shapes are
    /// ever drawn, so the wide layout's scale and side-by-side rules never apply.
    ///
    /// # Errors
    ///
    /// Fails, as the view does, on a chart with no months to label.
    pub fn html(&self) -> laravel::Result<String> {
        let lines = Translations::of(self.language);
        let content = self.content(&lines);
        let dark = self.theme.is_dark();
        let (width, height) = self.format.dimensions();
        let colours = Colours::of(dark);
        let hero_size: f64 = if self.kind == MonthlySummaryCard::Streak {
            340.0
        } else {
            268.0
        };
        // The hero is one line and must never leave its column: bounded by the room available.
        #[allow(clippy::cast_precision_loss, reason = "a short figure's length")]
        let hero_fit = 912.0 / (content.hero.chars().count() as f64 * 0.56).max(1.0);
        let hero_px = php_float_string(php_round(hero_size.min(hero_fit)));
        let viz = content.viz.html(&colours)?;
        let chips = if content.chips.is_empty() {
            String::new()
        } else {
            let mut chips = String::from("            <div class=\"chips\">\n                ");
            for chip in &content.chips {
                chips.push_str(&format!(
                    "                    <span class=\"chip\">{chip}</span>\n                "
                ));
            }
            chips.push_str("            </div>\n        ");
            chips
        };
        let badge = if self.pro {
            format!(
                "                <span class=\"badge mono\">\n                    {}\n                    {}\n                </span>\n            ",
                cards::sparkle(if dark { "#18181b" } else { "#ffffff" }),
                e(&lines.get("Standard member")),
            )
        } else {
            "                <span></span>\n            ".to_owned()
        };
        let story = if self.format == CardFormat::Story {
            "            /* Nearly twice as tall as the feed card, so the figure is centred\n               rather than stranded halfway down a field of background. */\n            .body { flex-grow: 1; justify-content: center; }\n        "
        } else {
            ""
        };

        Ok(format!(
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
        .hero {{ margin: 0; line-height: 0.82; font-weight: 700; letter-spacing: -0.055em; }}
        .label {{
            margin: 30px 0 0;
            font-size: 46px;
            line-height: 1.2;
            font-weight: 500;
            letter-spacing: -0.02em;
            color: {soft};
            text-wrap: pretty;
        }}
        .label strong {{ color: {ink}; font-weight: 600; }}
        .axis {{
            display: flex;
            justify-content: space-between;
            margin-top: 18px;
            font-size: 22px;
            letter-spacing: 0.1em;
            text-transform: uppercase;
            color: {muted};
        }}
        .chips {{ display: flex; gap: 16px; flex-wrap: wrap; }}
        .chip {{
            border: 2px solid {rule};
            border-radius: 999px;
            padding: 15px 26px;
            font-size: 27px;
            font-weight: 500;
            color: {soft};
        }}
        .chip strong {{ color: {ink}; font-weight: 600; }}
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
        .bars {{ display: flex; align-items: flex-end; }}
        .bars > div {{ flex-grow: 1; }}
        .rank {{ display: flex; align-items: center; gap: 20px; padding: 20px 0; border-bottom: 2px solid {track}; }}
        .rank-dot {{ width: 24px; height: 24px; border-radius: 6px; flex-shrink: 0; }}
        .rank-name {{ flex-grow: 1; font-size: 31px; font-weight: 500; }}
        .rank-pct {{ font-size: 31px; font-weight: 700; letter-spacing: -0.02em; }}
        .body {{ display: flex; flex-direction: column; }}
        .body-viz {{ min-width: 0; }}
        {story}            </style>
</head>
<body>
<div class="card">

    <div class="top">
        <span class="eyebrow mono">{month_label}</span>
        <span class="eyebrow mono">{kicker}</span>
    </div>

    <div class="body">
        <div class="body-hero">
            <p class="hero" style="font-size: {hero_px}px">{hero}</p>
            <p class="label">{label}</p>
        </div>

        <div class="body-viz">
            {viz}        </div>
    </div>

    <div>
        {chips}
        <div class="foot">
            {badge}
            <span class="lockup">
                <svg width="42" height="42" viewBox="0 0 24 24" fill="none" stroke="{ink}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 7h.01"/><path d="M3.4 18H12a8 8 0 0 0 8-8V7a4 4 0 0 0-7.28-2.3L2 20"/><path d="m20 7 2 .5-2 .5"/><path d="M10 18v3"/><path d="M14 17.75V21"/><path d="M7 18a6 6 0 0 0 3.84-10.61"/></svg>
                <span class="mono">whisper.money</span>
            </span>
        </div>
    </div>

</div>
</body>
</html>
"#,
            lang = self.language.replace('_', "-"),
            background = if dark { "#18181b" } else { "#ffffff" },
            ink = colours.ink,
            muted = colours.muted,
            soft = colours.soft,
            rule = colours.rule,
            track = colours.track,
            badge_background = if dark { "#fafafa" } else { "#18181b" },
            badge_ink = if dark { "#18181b" } else { "#ffffff" },
            month_label = e(&month_and_year(self.summary.period_start(), self.language)),
            kicker = e(&content.kicker),
            hero = e(&content.hero),
            label = content.label,
        ))
    }
}

/// The text colours of one skin.
struct Colours {
    ink: &'static str,
    muted: &'static str,
    soft: &'static str,
    rule: &'static str,
    track: &'static str,
    accent: &'static str,
}

impl Colours {
    const fn of(dark: bool) -> Self {
        if dark {
            Self {
                ink: "#fafafa",
                muted: "#71717a",
                soft: "#a1a1aa",
                rule: "#3f3f46",
                track: "#27272a",
                accent: "#34d399",
            }
        } else {
            Self {
                ink: "#18181b",
                muted: "#a1a1aa",
                soft: "#52525b",
                rule: "#e4e4e7",
                track: "#f4f4f5",
                accent: "#059669",
            }
        }
    }
}

/// The copy and the chart of one card: `CardPresenter::viewData()`. The label and the chips carry
/// markup of their own and go into the card as they are.
struct Content {
    kicker: String,
    hero: String,
    label: String,
    viz: Viz,
    chips: Vec<String>,
}

impl Card<'_> {
    /// The copy and the chart: `CardPresenter::viewData()`.
    fn content(&self, lines: &Translations) -> Content {
        let summary = self.summary;
        let language = self.language;
        let payload = &summary.payload;
        let month = month_name(summary.period_start(), language);
        let rate = figures::percent(as_float(figure(payload, "cashflow.savings_rate")), language, false, 1);

        match self.kind {
            MonthlySummaryCard::SavingsRate => Content {
                kicker: lines.get("Savings rate"),
                hero: rate,
                label: lines.line_with(
                    "of what came in during :month <strong>never left.</strong>",
                    &[("month", month)],
                ),
                viz: Viz::Bars(rate_series(payload, language)),
                chips: rate_chips(payload, language, lines),
            },
            MonthlySummaryCard::Streak => {
                let streak = as_int(figure(payload, "streak_months"));
                let label = if as_bool(figure(payload, "best_savings_rate_in_year")) {
                    lines.line_with(
                        "<strong>months in a row</strong> saving, and :month was the best of them.",
                        &[("month", month)],
                    )
                } else {
                    lines.get("<strong>months in a row</strong> saving.")
                };
                let series = rate_series(payload, language);
                let first_in_streak = series.len() as i64 - streak;
                let series = series
                    .into_iter()
                    .enumerate()
                    .map(|(index, point)| Point {
                        in_streak: index as i64 >= first_in_streak,
                        ..point
                    })
                    .collect();

                Content {
                    kicker: lines.get("Streak"),
                    hero: figures::count(streak, language),
                    label,
                    viz: Viz::Pills(series),
                    chips: vec![lines.line_with(
                        "<strong>:rate</strong> saved in :month",
                        &[("rate", &rate), ("month", month)],
                    )],
                }
            }
            MonthlySummaryCard::SpendingSplit => Content {
                kicker: lines.get("Where it went"),
                hero: figures::percent(as_float(figure(payload, "categories.top_share")), language, false, 1),
                label: lines.line_with(
                    "of what I spent in :month went on <strong>three things</strong>.",
                    &[("month", month)],
                ),
                viz: Viz::Split(spending_slices(payload, self.theme, language, lines)),
                chips: vec![lines.line_with(
                    "<strong>:count categories</strong> in total",
                    &[(
                        "count",
                        &figures::count(as_int(figure(payload, "categories.count")), language),
                    )],
                )],
            },
            MonthlySummaryCard::NetWorth => {
                let history = figure(payload, "net_worth.history")
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let first = history.first().map(|point| &point["month"]).unwrap_or(&Value::Null);

                Content {
                    kicker: lines.get("Net worth · 12 months"),
                    hero: figures::percent(as_float(figure(payload, "net_worth.year_percent")), language, true, 1),
                    label: lines.get("more than I had <strong>twelve months ago</strong>."),
                    viz: Viz::Line {
                        path: line_path(&history),
                        from: short_month(first, language),
                        to: short_month(&Value::from(summary.period.as_str()), language),
                    },
                    chips: vec![lines.line_with(
                        "<strong>:percent</strong> in :month alone",
                        &[
                            (
                                "percent",
                                &figures::percent(
                                    as_float(figure(payload, "net_worth.diff_percent")),
                                    language,
                                    true,
                                    1,
                                ),
                            ),
                            ("month", month),
                        ],
                    )],
                }
            }
            MonthlySummaryCard::SavingsGoal => {
                let name = as_text(figure(payload, "goal.name"));
                let percent = as_float(figure(payload, "goal.percent"));
                let eta = figure(payload, "goal.eta_month");

                Content {
                    hero: figures::percent(percent, language, false, 1),
                    label: lines.line_with("of <strong>:goal</strong> already saved.", &[("goal", &name)]),
                    kicker: name,
                    viz: Viz::Progress {
                        percent: percent.min(100.0),
                        from: lines.get("start"),
                        to: lines.get("target"),
                    },
                    chips: if eta.is_null() {
                        Vec::new()
                    } else {
                        vec![lines.line_with(
                            "on track for <strong>:month</strong>",
                            &[("month", &short_month(eta, language))],
                        )]
                    },
                }
            }
        }
    }
}

/// One month on a bar chart.
struct Point {
    label: String,
    height: i64,
    current: bool,
    recent: bool,
    in_streak: bool,
}

/// One slice of the spending split.
struct Slice {
    name: String,
    share: f64,
    label: String,
    colour: &'static str,
}

/// The chart under the figure, one per kind of card (the `cards.partials.viz-*` views).
enum Viz {
    Bars(Vec<Point>),
    Pills(Vec<Point>),
    Split(Vec<Slice>),
    Line { path: String, from: String, to: String },
    Progress { percent: f64, from: String, to: String },
}

impl Viz {
    /// The chart as its partial renders it, starting on the line the include sits on.
    fn html(&self, colours: &Colours) -> laravel::Result<String> {
        let html = match self {
            Self::Bars(series) => {
                let mut html =
                    String::from("<div class=\"bars\" style=\"gap: 14px; height: 210px; margin-top: 74px\">\n    ");
                for point in series {
                    let background = if point.current {
                        colours.accent
                    } else if point.recent {
                        colours.rule
                    } else {
                        colours.track
                    };
                    html.push_str(&format!(
                        "        <div style=\"height: {}%; border-radius: 4px; background: {background}\"></div>\n    ",
                        point.height.max(6)
                    ));
                }
                html.push_str("</div>\n");
                html.push_str(&axis(series)?);
                html
            }
            Self::Pills(series) => {
                let mut html =
                    String::from("<div class=\"bars\" style=\"gap: 12px; height: 150px; margin-top: 58px\">\n    ");
                for point in series {
                    html.push_str(&format!(
                        "        <div style=\"height: {}%; border-radius: 6px; background: {}\"></div>\n    ",
                        point.height.max(6),
                        if point.in_streak { colours.accent } else { colours.track }
                    ));
                }
                html.push_str("</div>\n<div class=\"bars\" style=\"gap: 12px; margin-top: 14px\">\n    ");
                for point in series {
                    html.push_str(&format!(
                        "        <div style=\"height: 8px; border-radius: 4px; background: {}\"></div>\n    ",
                        if point.in_streak { colours.accent } else { "transparent" }
                    ));
                }
                html.push_str("</div>\n");
                html.push_str(&axis(series)?);
                html
            }
            Self::Split(slices) => {
                let blocks = slices.iter().map(|slice| {
                    format!(
                        "width: {}%; background: {}",
                        php_float_string(slice.share),
                        slice.colour
                    )
                });
                let mut html = row(
                    "style=\"display: flex; height: 64px; border-radius: 8px; overflow: hidden; margin-top: 68px\"",
                    blocks,
                );
                html.push_str("<div style=\"margin-top: 34px\">\n    ");
                for slice in slices {
                    html.push_str(&format!(
                        "        <div class=\"rank\">\n            <span class=\"rank-dot\" style=\"background: {colour}\"></span>\n            <span class=\"rank-name\">{name}</span>\n            <span class=\"rank-pct\">{label}</span>\n        </div>\n    ",
                        colour = slice.colour,
                        name = e(&slice.name),
                        label = e(&slice.label),
                    ));
                }
                html.push_str("</div>\n");
                html
            }
            Self::Line { path, from, to } => format!(
                "<div style=\"margin-top: 76px\">\n    <svg width=\"100%\" height=\"290\" viewBox=\"0 0 900 300\" preserveAspectRatio=\"none\" fill=\"none\">\n        <path d=\"{path}\" stroke=\"{ink}\" stroke-width=\"6\" stroke-linecap=\"round\" stroke-linejoin=\"round\" vector-effect=\"non-scaling-stroke\"/>\n    </svg>\n</div>\n<div class=\"axis mono\">\n    <span>{from}</span>\n    <span>{to}</span>\n</div>\n",
                path = e(path),
                ink = colours.ink,
                from = e(from),
                to = e(to),
            ),
            Self::Progress { percent, from, to } => format!(
                "<div style=\"margin-top: 76px\">\n    <div style=\"height: 72px; border-radius: 10px; background: {track}; overflow: hidden\">\n        <div style=\"width: {percent}%; height: 100%; border-radius: 10px; background: {ink}\"></div>\n    </div>\n    <div class=\"axis mono\" style=\"margin-top: 14px\">\n        <span>{from}</span>\n        <span>{to}</span>\n    </div>\n</div>\n",
                track = colours.track,
                percent = php_float_string(*percent),
                ink = colours.ink,
                from = e(from),
                to = e(to),
            ),
        };

        Ok(html)
    }
}

/// A row of blocks as a partial's `@foreach` writes it: each styled `div` on a line of its own.
fn row(attributes: &str, styles: impl Iterator<Item = String>) -> String {
    let mut html = format!("<div {attributes}>\n    ");
    for style in styles {
        html.push_str(&format!("        <div style=\"{style}\"></div>\n    "));
    }
    html.push_str("</div>\n");

    html
}

/// The first and last month under a bar chart. The view reads `$series[0]`, so a chart with no
/// months fails to draw, as PHP's does.
fn axis(series: &[Point]) -> laravel::Result<String> {
    let (Some(first), Some(last)) = (series.first(), series.last()) else {
        return Err(laravel::Error::msg("Undefined array key 0"));
    };

    Ok(format!(
        "<div class=\"axis mono\">\n    <span>{}</span>\n    <span>{}</span>\n</div>\n",
        e(&first.label),
        e(&last.label)
    ))
}

fn rate_chips(payload: &Value, language: &str, lines: &Translations) -> Vec<String> {
    let mut chips = Vec::new();
    let streak = as_int(figure(payload, "streak_months"));
    let budgets = as_int(figure(payload, "budgets.total"));

    if streak > 1 {
        chips.push(lines.line_with(
            "<strong>:count months</strong> in a row saving",
            &[("count", &figures::count(streak, language))],
        ));
    }
    if budgets > 0 {
        chips.push(lines.line_with(
            "<strong>:met of :total</strong> budgets met",
            &[
                ("met", &figures::count(as_int(figure(payload, "budgets.met")), language)),
                ("total", &figures::count(budgets, language)),
            ],
        ));
    }

    chips
}

/// A year of savings rates as bar heights, the last few months a step darker (`rateSeries()`).
fn rate_series(payload: &Value, language: &str) -> Vec<Point> {
    let history = figure(payload, "savings_rate_history")
        .as_array()
        .cloned()
        .unwrap_or_default();
    let peak = history
        .iter()
        .map(|point| as_float(&point["rate"]))
        .fold(None, |peak: Option<f64>, rate| {
            Some(peak.map_or(rate, |peak| peak.max(rate)))
        })
        .unwrap_or(1.0)
        .max(1.0);
    let last = history.len() as i64 - 1;

    history
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let index = index as i64;
            #[allow(clippy::cast_possible_truncation, reason = "a percentage")]
            let height = php_round(as_float(&point["rate"]).max(0.0) / peak * 100.0) as i64;

            Point {
                label: short_month(&point["month"], language),
                height,
                current: index == last,
                recent: index >= last - 3,
                in_streak: false,
            }
        })
        .collect()
}

/// The month's three biggest categories, then everything else when it is worth a slice.
fn spending_slices(payload: &Value, theme: CardTheme, language: &str, lines: &Translations) -> Vec<Slice> {
    let shades = if theme.is_dark() { DARK_SHADES } else { LIGHT_SHADES };
    let mut slices: Vec<Slice> = figure(payload, "categories.top")
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(index, category)| {
            let share = as_float(&category["share"]);

            Slice {
                name: as_text(&category["name"]),
                share,
                label: figures::percent(share, language, false, 1),
                colour: shades.get(index).copied().unwrap_or(shades[2]),
            }
        })
        .collect();
    let rest = php_round_to(100.0 - slices.iter().map(|slice| slice.share).sum::<f64>(), 1);

    if rest > 0.5 {
        slices.push(Slice {
            name: lines.get("Everything else"),
            share: rest,
            label: figures::percent(rest, language, false, 1),
            colour: shades[3],
        });
    }

    slices
}

/// The net worth trend normalised into the viewbox: only the shape survives (`linePath()`).
#[allow(clippy::cast_precision_loss, reason = "net worth in minor units fits an f64's range")]
fn line_path(history: &[Value]) -> String {
    let values: Vec<i64> = history.iter().map(|point| as_int(&point["value"])).collect();

    if values.len() < 2 {
        return format!("M0 150 L{} 150", php_float_string(LINE_VIEW_WIDTH));
    }

    let low = values.iter().copied().min().unwrap_or(0);
    let span = (values.iter().copied().max().unwrap_or(0) - low).max(1);
    // Inset both ends: a point sitting exactly on the viewbox edge has half its stroke clipped.
    let inset = 10.0;
    let step = (LINE_VIEW_WIDTH - inset * 2.0) / (values.len() - 1) as f64;

    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let x = php_round_to(inset + index as f64 * step, 1);
            let y = php_round_to(280.0 - (value - low) as f64 / span as f64 * 250.0, 1);
            let command = if index == 0 { 'M' } else { 'L' };

            format!("{command}{} {}", php_float_string(x), php_float_string(y))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A `Y-m` period as `MMM YY`, or nothing when there isn't one (`shortMonth()`).
fn short_month(period: &Value, language: &str) -> String {
    period
        .as_str()
        .and_then(|period| format!("{period}-01").parse::<Date>().ok())
        .map(|month| short_month_and_year(month, language))
        .unwrap_or_default()
}

fn directory(summary_id: &str) -> String {
    format!("monthly-summaries/{summary_id}")
}

/// Draws everything this month can show, in one browser, before anybody asks for it. Best-effort:
/// a card that doesn't come out here is drawn the first time it is downloaded (`warm()`).
pub async fn warm(summary: &MonthlySummary, kinds: &[MonthlySummaryCard], language: &str, pro: bool) {
    if let Err(error) = try_warm(summary, kinds, language, pro).await {
        tracing::error!(error = %error, summary = %summary.id, "monthly summary cards were not drawn");
    }
}

async fn try_warm(
    summary: &MonthlySummary,
    kinds: &[MonthlySummaryCard],
    language: &str,
    pro: bool,
) -> laravel::Result<()> {
    let disk = storage::disk(DISK)?;
    let mut pages = Vec::new();

    for &kind in kinds {
        for format in [CardFormat::Feed, CardFormat::Story] {
            for theme in [CardTheme::Light, CardTheme::Dark] {
                let card = Card {
                    summary,
                    kind,
                    format,
                    theme,
                    language,
                    pro,
                };
                let path = card.path_on_disk();
                if !disk.exists(&path).await? {
                    pages.push(card.page(path)?);
                }
            }
        }
    }

    cards::shoot(pages).await
}

/// Throws away every card drawn for `summary`, once its figures have changed (`forget()`).
///
/// # Errors
///
/// Fails when the disk can't be written.
pub async fn forget(summary: &MonthlySummary) -> laravel::Result<()> {
    storage::disk(DISK)?
        .delete_directory(&directory(&summary.id.to_string()))
        .await?;

    Ok(())
}

/// Throws away the cards of this reader's earlier months in the same space; an old report draws
/// them again on the spot (`forgetBefore()`).
///
/// # Errors
///
/// Fails when the summaries can't be read or the disk written.
pub async fn forget_before(summary: &MonthlySummary) -> laravel::Result<()> {
    let earlier = MonthlySummary::query()
        .filter(
            MonthlySummary::user_id.eq(summary.user_id)
                & MonthlySummary::space_id.eq(summary.space_id)
                & MonthlySummary::period.lt(summary.period.as_str()),
        )
        .get()
        .await?;
    let disk = storage::disk(DISK)?;

    for earlier in earlier {
        disk.delete_directory(&directory(&earlier.id.to_string())).await?;
    }

    Ok(())
}

/// Every card the month can show, drawn ahead of the screen, and the earlier months' thrown away
/// (`Summaries::prepareCards()`). The send queues it once the email is out (`WarmMonthlySummaryCardsJob`),
/// so until then a card is drawn the first time the screen asks for it.
///
/// # Errors
///
/// Fails when the earlier months' cards can't be thrown away.
pub async fn prepare(summary: &MonthlySummary, language: &str, pro: bool) -> laravel::Result<()> {
    let mut kinds = vec![summary.card];
    kinds.extend(card_picker::alternatives(&summary.payload, Some(summary.card)));

    warm(summary, &kinds, language, pro).await;
    forget_before(summary).await
}

/// The card that rides inside the email, drawn now (`Summaries::primaryCardUrl()`). Failing to draw
/// it must not cost the reader their report, so a failure is logged and the email drops the image.
pub async fn primary_card_url(summary: &MonthlySummary, language: &str, pro: bool) -> Option<String> {
    let card = Card {
        summary,
        kind: summary.card,
        format: CardFormat::Feed,
        theme: CardTheme::Light,
        language,
        pro,
    };

    match card.url().await {
        Ok(url) => Some(url),
        Err(error) => {
            tracing::error!(summary_id = %summary.id, exception = %error, "Monthly summary card could not be rendered.");

            None
        }
    }
}
