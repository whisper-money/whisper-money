//! `banks:set-logo`: an operator gives a bank the picture at a URL as its logo, stored on the public
//! disk as a PNG of at most 250 pixels a side.

use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};
use laravel::console::{Console, command};
use laravel::http::client::{self as http, Error};
use laravel::model::update;
use laravel::storage;
use laravel::str::Uuid;
use laravel::time::ToSpan;

use super::banks::{USER_AGENT, public_directory};
use super::console_output;
use crate::models::Bank;
use crate::models::concerns::SoftDeletes;

/// The longest side a logo is stored with, in pixels.
const MAX_SIDE: u32 = 250;

/// The most memory a picture may take decoded: 8192 pixels a side. A file of a few bytes can declare
/// one of gigabytes.
const MAX_DECODED_BYTES: u64 = 8192 * 8192 * 4;

/// Download an image from a URL, process it, and set it as the logo for a bank
// @parity command:banks:set-logo
#[command("banks:set-logo")]
pub async fn set_bank_logo(
    /// The UUID of the bank
    bank: Option<String>,
    /// The image URL to download
    url: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let id = match bank {
        Some(bank) => bank,
        None => {
            console
                .ask("Which bank UUID should the logo be set for?")
                .placeholder("E.g. 01234567-89ab-cdef-0123-456789abcdef")
                .required(true)
                .await?
        }
    };
    let url = match url {
        Some(url) => url,
        None => {
            console
                .ask("What is the image URL to download?")
                .placeholder("E.g. https://example.com/logo.png")
                .required(true)
                .await?
        }
    };

    let Some(mut bank) = find(&id).await? else {
        console_output::error(console, &format!("Bank not found: {id}"));
        return Ok(1);
    };
    public_directory()?;
    let picture = match download(&url).await? {
        Ok(picture) => picture,
        Err(refusal) => {
            console_output::error(console, &refusal);
            return Ok(1);
        }
    };
    let logo = match decode(&picture) {
        Ok(logo) => logo,
        Err(error) => {
            console_output::error(console, &format!("Downloaded file is not a valid image: {error}"));
            return Ok(1);
        }
    };

    let (width, height) = logo.dimensions();
    if width != height {
        console_output::error(console, &format!("Image is not square ({width}×{height}) — skipping."));
        return Ok(1);
    }
    console_output::info(console, &format!("Image downloaded ({width}×{height}px)."));
    let logo = if width > MAX_SIDE {
        console_output::info(console, &format!("Resized to {MAX_SIDE}×{MAX_SIDE}px."));
        scaled_down(&logo, MAX_SIDE)
    } else {
        logo
    };

    let mut png = Cursor::new(Vec::new());
    logo.write_to(&mut png, ImageFormat::Png)?;
    let path = format!("banks/logos/{}.png", bank.id);
    let disk = storage::disk("public")?;
    disk.put(&path, png.into_inner()).await?;
    let logo_url = disk.url(&path).await?;
    update!(bank {
        logo: Some(logo_url.clone())
    })
    .await?;

    console_output::info(console, &format!("Logo updated for \"{}\".", bank.name));
    console_output::info(console, &format!("Stored at: {logo_url}"));

    Ok(0)
}

async fn find(id: &str) -> laravel::Result<Option<Bank>> {
    let Ok(id) = id.parse::<Uuid>() else {
        return Ok(None);
    };

    Bank::query()
        .filter(Bank::id.eq(id) & Bank::not_deleted())
        .first()
        .await
}

/// The picture at `url`, or why it can't be used.
async fn download(url: &str) -> laravel::Result<Result<Vec<u8>, String>> {
    let response = match http::get(url).user_agent(USER_AGENT).timeout(30.seconds()).send().await {
        Ok(response) => response,
        Err(Error::Invalid(error)) if error.is_stray() => return Err(Error::Invalid(error).into()),
        Err(error) => return Ok(Err(format!("Failed to connect to URL: {error}"))),
    };
    if response.failed() {
        return Ok(Err(format!(
            "Failed to download image: HTTP {}",
            response.status().as_u16()
        )));
    }
    let content_type = response.header("Content-Type").unwrap_or_default().to_lowercase();
    if !content_type.starts_with("image/") {
        return Ok(Err(format!(
            "URL does not point to an image (Content-Type: {content_type})."
        )));
    }

    Ok(Ok(response.bytes().to_vec()))
}

/// The picture whatever its extension says, a photo turned the way its EXIF data asks for.
fn decode(picture: &[u8]) -> Result<RgbaImage, ImageError> {
    let reader = ImageReader::new(Cursor::new(picture)).with_guessed_format()?;
    let is_jpeg = reader.format() == Some(ImageFormat::Jpeg);
    let mut decoder = reader.into_decoder()?;
    // `ImageReader::decode()` checks this itself, but doesn't tell the orientation.
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    limits.reserve(decoder.total_bytes())?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    if is_jpeg {
        image.apply_orientation(orientation);
    }

    Ok(image.into_rgba8())
}

/// A square picture at `side` pixels, each the average of the area it covers, as GD's
/// `imagecopyresampled` does. Colours weigh by their opacity: the resizers of `image` don't, which
/// leaves a dark edge around a logo on a transparent background.
fn scaled_down(picture: &RgbaImage, side: u32) -> RgbaImage {
    let covered = coverage(picture.width(), side);

    RgbaImage::from_fn(side, side, |x, y| {
        let (mut colour, mut opacity, mut area) = ([0.0; 3], 0.0, 0.0);
        for &(source_y, height) in &covered[y as usize] {
            for &(source_x, width) in &covered[x as usize] {
                let Rgba([red, green, blue, alpha]) = *picture.get_pixel(source_x, source_y);
                let weight = width * height;
                let visible = weight * f64::from(alpha);
                for (sum, channel) in colour.iter_mut().zip([red, green, blue]) {
                    *sum += visible * f64::from(channel);
                }
                opacity += visible;
                area += weight;
            }
        }
        if opacity == 0.0 {
            return Rgba([255, 255, 255, 0]);
        }
        let [red, green, blue] = colour.map(|sum| to_channel(sum / opacity));

        Rgba([red, green, blue, to_channel(opacity / area)])
    })
}

/// For each of `side` pixels, the pixels of a line of `length` it covers and how much of each.
fn coverage(length: u32, side: u32) -> Vec<Vec<(u32, f64)>> {
    let scale = f64::from(length) / f64::from(side);

    (0..side)
        .map(|pixel| {
            let (from, to) = (f64::from(pixel) * scale, f64::from(pixel + 1) * scale);
            (0..length)
                .map(|source| {
                    let start = f64::from(source);
                    (source, (start + 1.0).min(to) - start.max(from))
                })
                .filter(|(_, share)| *share > 0.0)
                .collect()
        })
        .collect()
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a byte"
)]
fn to_channel(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}
