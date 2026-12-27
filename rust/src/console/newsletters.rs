//! `newsletters:draft` and `newsletters:send-scheduled`.

use std::io::Read;

use laravel::console::{Console, command};
use serde_json::{Map, Value};

use crate::config::mail::{DEFAULT_NEWSLETTER_SENDER, NewsletterSenders};
use crate::enums::NewsletterStatus;
use crate::models::Newsletter;
use crate::services::newsletters::{self, DraftFields};

/// `SaveNewsletterRequest::BODY_MAX`.
const BODY_MAX: usize = 100_000;

/// Create or update a newsletter draft from JSON (never sends or schedules it)
// @parity command:newsletters:draft
#[command("newsletters:draft")]
pub async fn draft(
    /// JSON file with subject_es, subject_en, preheader_es, preheader_en, body_es, body_en and sender; "-" reads it from stdin
    #[arg(default_value = "-")]
    path: String,
    /// Update this draft instead of creating a new one
    #[arg(long)]
    id: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(mut input) = read_input(&path, console) else {
        return Ok(1);
    };
    input
        .entry("sender")
        .or_insert_with(|| Value::from(DEFAULT_NEWSLETTER_SENDER));

    let errors = validate(&input);
    if !errors.is_empty() {
        for error in errors {
            console.error(error);
        }
        return Ok(1);
    }

    // `! $id`: PHP reads "0" as no id too.
    let id = id.filter(|id| !id.is_empty() && id != "0");
    let saved = newsletters::save_draft(id.as_deref(), &validated(&input)).await?;
    let Some(newsletter) = saved else {
        console.error("Only an existing draft can be updated.");
        return Ok(1);
    };

    let verb = if id.is_some() { "Updated" } else { "Created" };
    console.info(format!("{verb} draft {}: {}", newsletter.id, newsletter.subject_es));
    console.line(laravel::url::to(&format!("/admin/newsletters/{}", newsletter.id)));

    Ok(0)
}

/// The file's JSON object, or `None` once the reason it isn't one was printed.
fn read_input(path: &str, console: &mut Console) -> Option<Map<String, Value>> {
    let bytes = if path == "-" {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes).ok().map(|_| bytes)
    } else {
        std::fs::read(path).ok()
    };
    let Some(bytes) = bytes else {
        console.error(format!("Cannot read {path}."));
        return None;
    };
    let Ok(json) = String::from_utf8(bytes) else {
        console.error("Invalid JSON: Malformed UTF-8 characters, possibly incorrectly encoded");
        return None;
    };

    match serde_json::from_str::<Value>(&json) {
        Ok(Value::Object(input)) if !input.is_empty() => Some(input),
        // PHP's `array_is_list([])` is true: an empty object is a list to it.
        Ok(_) => {
            console.error("The JSON must be an object.");
            None
        }
        // Past the UTF-8 check, every failure left is `json_decode`'s "Syntax error".
        Err(_) => {
            console.error("Invalid JSON: Syntax error");
            None
        }
    }
}

/// `SaveNewsletterRequest::fieldRules(required: true)` with Laravel's messages, in the rules'
/// order. A failed `required` stops that field's other rules, as an implicit rule does.
fn validate(input: &Map<String, Value>) -> Vec<String> {
    let fields: [(&str, bool, usize); 6] = [
        ("subject_es", true, 255),
        ("subject_en", true, 255),
        ("preheader_es", false, 255),
        ("preheader_en", false, 255),
        ("body_es", true, BODY_MAX),
        ("body_en", true, BODY_MAX),
    ];
    let mut errors = Vec::new();
    for (key, required, max) in fields {
        let attribute = key.replace('_', " ");
        let value = input.get(key).unwrap_or(&Value::Null);
        if is_empty(value) {
            if required {
                errors.push(format!("The {attribute} field is required."));
            }
            continue;
        }
        match value.as_str() {
            Some(text) if text.chars().count() > max => {
                errors.push(format!(
                    "The {attribute} field must not be greater than {max} characters."
                ));
            }
            Some(_) => {}
            None => errors.push(format!("The {attribute} field must be a string.")),
        }
    }

    let sender = input.get("sender").unwrap_or(&Value::Null);
    if is_empty(sender) {
        errors.push("The sender field is required.".to_owned());
    } else {
        match sender.as_str() {
            Some(key) if NewsletterSenders::keys().contains(&key) => {}
            Some(_) => errors.push("The selected sender is invalid.".to_owned()),
            None => {
                errors.push("The sender field must be a string.".to_owned());
                errors.push("The selected sender is invalid.".to_owned());
            }
        }
    }

    errors
}

/// `validateRequired`'s empty: null, a blank string, an empty array (`json_decode` makes `[]` and
/// `{}` both one).
fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        _ => false,
    }
}

/// `$validator->validated()`: the validated fields, a preheader only when the JSON has its key.
fn validated(input: &Map<String, Value>) -> DraftFields {
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let preheader = |key: &str| input.get(key).map(|value| value.as_str().map(str::to_owned));

    DraftFields {
        subject_es: text("subject_es"),
        subject_en: text("subject_en"),
        preheader_es: preheader("preheader_es"),
        preheader_en: preheader("preheader_en"),
        body_es: text("body_es"),
        body_en: text("body_en"),
        sender: text("sender"),
    }
}

/// Send every scheduled newsletter whose time has come, and resume any stalled fan-out
// @parity command:newsletters:send-scheduled
#[command("newsletters:send-scheduled")]
pub async fn send_scheduled(console: &mut Console) -> laravel::Result<u8> {
    let due = Newsletter::query()
        .filter(
            Newsletter::status.eq(NewsletterStatus::Scheduled)
                & Newsletter::scheduled_at.le(laravel::now().timestamp()),
        )
        .get()
        .await?;

    let mut sent = 0;
    for newsletter in due {
        if newsletters::send_scheduled(&newsletter).await? {
            console.info(format!(
                "Sending newsletter {}: {}",
                newsletter.id, newsletter.subject_en
            ));
            sent += 1;
        }
    }

    let resumed = newsletters::resume_stalled().await?;
    if resumed > 0 {
        console.warn(format!(
            "Resumed the fan-out of {resumed} newsletter(s) stuck in sending."
        ));
    }
    if sent == 0 {
        console.info("No scheduled newsletters are due.");
    }

    Ok(0)
}
