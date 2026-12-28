//! `App\Http\Controllers\NewsletterOpenController`: the open pixel at the bottom of a newsletter,
//! one transparent 1×1 GIF per reader, served by us so no third party learns who read what.
//!
//! The URL is signed for one recipient row. A bad signature or an unknown row still gets the GIF:
//! a mail client that meets an error shows a broken image, and the reader did nothing wrong. Only a
//! timestamp and a counter are stored: no IP, no user agent.

use laravel::http::HeaderValue;
use laravel::prelude::*;

use crate::models::newsletter_recipient;

/// A transparent 1×1 GIF.
const PIXEL: &[u8] = &[
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
    0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02,
    0x01, 0x44, 0x00, 0x3b,
];

// @parity route:GET /newsletters/open/{recipientId}
pub async fn show(Params(recipient): Params<String>, request: Request) -> laravel::Result<Response> {
    if request.has_valid_signature() {
        newsletter_recipient::record_open(&recipient).await?;
    }

    Ok(PIXEL
        .to_vec()
        .into_response()
        .with_header("content-type", HeaderValue::from_static("image/gif"))
        .with_header(
            "cache-control",
            HeaderValue::from_static("no-store, no-cache, must-revalidate, max-age=0"),
        )
        .with_header("pragma", HeaderValue::from_static("no-cache"))
        .with_header("expires", HeaderValue::from_static("0")))
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    #[test]
    fn the_pixel_is_the_known_gif() {
        let known = base64::engine::general_purpose::STANDARD
            .decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")
            .unwrap();

        assert_eq!(super::PIXEL, known.as_slice());
    }
}
