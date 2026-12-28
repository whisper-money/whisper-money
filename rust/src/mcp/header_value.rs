//! laravel/mcp's `HeaderValue`: the value of an `Mcp-*` header, written `=?base64?…?=` when it
//! holds what a header can't.

use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

const PREFIX: &[u8] = b"=?base64?";
const SUFFIX: &[u8] = b"?=";

/// PHP's `base64_decode` takes leftover bits, and padding or none.
pub const LENIENT_BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub struct HeaderValue(Vec<u8>);

impl HeaderValue {
    #[must_use]
    pub fn new(value: &[u8]) -> Self {
        Self(value.to_vec())
    }

    /// Reads a header, decoding it when it is encoded.
    #[must_use]
    pub fn from_header(header: &[u8]) -> Self {
        if !is_encoded(header) {
            return Self::new(header);
        }
        // `=?base64?=` starts and ends as an encoded value does, with nothing in between.
        let encoded = header
            .get(PREFIX.len()..header.len() - SUFFIX.len())
            .unwrap_or_default();
        let decoded = (encoded.len() % 4 == 0)
            .then(|| LENIENT_BASE64.decode(encoded).ok())
            .flatten();

        Self(decoded.unwrap_or_else(|| header.to_vec()))
    }

    #[must_use]
    pub fn matches(&self, value: &str) -> bool {
        self.0 == value.as_bytes()
    }

    /// The value as a message shows it: encoded when it isn't printable text.
    #[must_use]
    pub fn printable(&self) -> String {
        match std::str::from_utf8(&self.0) {
            Ok(text) if !text.chars().any(char::is_control) || self.fits_a_header() => text.to_owned(),
            _ => {
                let encoded = base64::engine::general_purpose::STANDARD.encode(&self.0);

                format!("=?base64?{encoded}?=")
            }
        }
    }

    fn fits_a_header(&self) -> bool {
        let visible = |byte: Option<&u8>| byte.is_some_and(u8::is_ascii_graphic);

        !is_encoded(&self.0) && is_safe(&self.0) && visible(self.0.first()) && visible(self.0.last())
    }
}

/// Whether a header holds only visible ASCII, spaces and tabs.
#[must_use]
pub fn is_safe(header: &[u8]) -> bool {
    header.iter().all(|byte| matches!(byte, 0x20..=0x7E | b'\t'))
}

fn is_encoded(value: &[u8]) -> bool {
    value.starts_with(PREFIX) && value.ends_with(SUFFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_is_only_ascii() {
        assert!(is_safe(b"tools/call\t~"));
        assert!(!is_safe("é".as_bytes()));
        assert!(!is_safe(b"a\x7f"));
    }

    #[test]
    fn an_encoded_header_holds_any_text_and_is_shown_encoded_when_unprintable() {
        assert!(HeaderValue::from_header("=?base64?w6kvMQ==?=".as_bytes()).matches("é/1"));
        assert_eq!(HeaderValue::from_header(b"=?base64?w6kvMQ==?=").printable(), "é/1");
        assert_eq!(HeaderValue::new(b"\xff").printable(), "=?base64?/w==?=");
        assert_eq!(HeaderValue::new(b"a\nb").printable(), "=?base64?YQpi?=");
    }
}
