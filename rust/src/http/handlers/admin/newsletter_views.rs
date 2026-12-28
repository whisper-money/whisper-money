//! What the admin pages show of a newsletter besides its fields: both rendered versions
//! (`NewsletterPreviews`) and how its copies did (`NewsletterStats`).

use laravel::db::{self, FromRow, col};
use serde_json::{Map, Value, json};

use crate::enums::NewsletterRecipientStatus;
use crate::models::Newsletter;
use crate::services::newsletters;
use crate::support::money::round_half_away_to;

/// Both language versions, rendered with the real email layout for the admin's preview frame.
///
/// Rendered for no reader on purpose: with a reader the footer would carry their live one-click
/// unsubscribe link, and a click inside the frame would follow it and unsubscribe the admin.
/// Without one the link is `#` and `{name}` falls back the way it does for a reader with no name.
pub fn previews(newsletter: &Newsletter) -> laravel::Result<Map<String, Value>> {
    Newsletter::LOCALES
        .into_iter()
        .map(|locale| {
            Ok((
                locale.to_owned(),
                Value::String(newsletters::render_html(newsletter, locale, None)?),
            ))
        })
        .collect()
}

#[derive(FromRow)]
struct Group {
    locale: String,
    status: String,
    recipients: i64,
    opened: i64,
    bounced: i64,
    unsubscribed: i64,
}

const STATUSES: [NewsletterRecipientStatus; 5] = [
    NewsletterRecipientStatus::Queued,
    NewsletterRecipientStatus::Sending,
    NewsletterRecipientStatus::Sent,
    NewsletterRecipientStatus::Skipped,
    NewsletterRecipientStatus::Failed,
];

/// How the copies did, overall and per language, counted from the recipient rows in one grouped
/// query. Never lists who got what. `opened` counts unique opens (a row with `opened_at`), and the
/// open rate is over the copies the mailer accepted (`sent`).
pub async fn stats(newsletter: &Newsletter) -> laravel::Result<Value> {
    // count(column) skips nulls: one row per reader, so these are unique opens, bounces and
    // unsubscribes.
    let groups = db::table("newsletter_recipients")
        .filter(col("newsletter_id").eq(newsletter.id))
        .select((
            "locale",
            "status",
            db::raw!("count(*)").alias("recipients"),
            db::raw!("count(opened_at)").alias("opened"),
            db::raw!("count(bounced_at)").alias("bounced"),
            db::raw!("count(unsubscribed_at)").alias("unsubscribed"),
        ))
        .group_by(["locale", "status"])
        .get::<Group>()
        .await?;

    let mut buckets = vec![("total".to_owned(), empty())];
    buckets.extend(Newsletter::LOCALES.map(|locale| (locale.to_owned(), empty())));

    for group in &groups {
        // A copy's locale is always one of the versions' (`Newsletter::locale_for`).
        for (_, breakdown) in buckets
            .iter_mut()
            .filter(|(key, _)| key == "total" || *key == group.locale)
        {
            add(breakdown, group);
        }
    }

    Ok(Value::Object(
        buckets
            .into_iter()
            .map(|(key, mut breakdown)| {
                with_open_rate(&mut breakdown);
                (key, Value::Object(breakdown))
            })
            .collect(),
    ))
}

fn empty() -> Map<String, Value> {
    let mut breakdown = Map::new();
    breakdown.insert("recipients".to_owned(), json!(0));
    for status in STATUSES {
        breakdown.insert(status.as_str().to_owned(), json!(0));
    }
    breakdown.insert("opened".to_owned(), json!(0));
    breakdown.insert("open_rate".to_owned(), Value::Null);
    breakdown.insert("bounced".to_owned(), json!(0));
    breakdown.insert("unsubscribed".to_owned(), json!(0));

    breakdown
}

fn add(breakdown: &mut Map<String, Value>, group: &Group) {
    for (key, count) in [
        (group.status.as_str(), group.recipients),
        ("recipients", group.recipients),
        ("opened", group.opened),
        ("bounced", group.bounced),
        ("unsubscribed", group.unsubscribed),
    ] {
        let total = breakdown.get(key).and_then(Value::as_i64).unwrap_or(0) + count;
        breakdown.insert(key.to_owned(), json!(total));
    }
}

/// The share of the sent copies that were opened, rounded to four decimals as PHP's `round` does;
/// `null` before anything was sent.
fn with_open_rate(breakdown: &mut Map<String, Value>) {
    let count = |key: &str| breakdown.get(key).and_then(Value::as_i64).unwrap_or(0);
    let (sent, opened) = (count("sent"), count("opened"));
    let rate = if sent > 0 {
        #[allow(clippy::cast_precision_loss, reason = "recipient counts are far below 2^52")]
        let ratio = opened as f64 / sent as f64;
        json!(round_half_away_to(ratio, 4))
    } else {
        Value::Null
    };

    breakdown.insert("open_rate".to_owned(), rate);
}
