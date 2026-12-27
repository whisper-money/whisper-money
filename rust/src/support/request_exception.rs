//! `Illuminate\Http\Client\RequestException`'s message: the status, then the first bytes of the
//! body as Guzzle's `Message::bodySummary()` quotes them (`RequestException::$truncateAt`).

use std::sync::LazyLock;

use laravel::http::client::Response;
use regex::Regex;

/// How many bytes of a failed response's body the message quotes.
const SUMMARY_BYTES: usize = 120;

static NOT_PRINTABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{L}\p{M}\p{N}\p{P}\p{S}\p{Z}\n\r\t]").expect("a pattern"));

/// `RequestException::prepareMessage()` for `response`.
#[must_use]
pub fn message(response: &Response) -> String {
    message_for(response.status().as_u16(), response.bytes())
}

/// `RequestException::prepareMessage()` for a response of `status` with `body`.
#[must_use]
pub fn message_for(status: u16, body: &[u8]) -> String {
    match body_summary(body) {
        Some(summary) => format!("HTTP request returned status code {status}:\n{summary}\n"),
        None => format!("HTTP request returned status code {status}"),
    }
}

/// The body's first bytes, with a character cut in half dropped and `(truncated...)` marked; none
/// for an empty body, or one with bytes that aren't printable UTF-8.
fn body_summary(body: &[u8]) -> Option<String> {
    if body.is_empty() {
        return None;
    }
    let summary = if body.len() > SUMMARY_BYTES {
        let head = &body[..SUMMARY_BYTES];
        let head = match std::str::from_utf8(head) {
            Ok(_) => head,
            Err(error) if error.error_len().is_none() => &head[..error.valid_up_to()],
            Err(_) => head,
        };
        let mut summary = String::from_utf8(head.to_vec()).ok()?;
        summary.push_str(" (truncated...)");
        summary
    } else {
        String::from_utf8(body.to_vec()).ok()?
    };

    (!NOT_PRINTABLE.is_match(&summary)).then_some(summary)
}
