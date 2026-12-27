//! `banks:set-logo` against PHP, replaying `fixtures/bank-logo-by-php.json`: from the same bank and
//! server's answer it must print the same, leave the same logo and store the same picture. The PNGs
//! are compared pixel by pixel, not byte by byte: each library compresses its own way.

use app::models::Bank;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use image::RgbaImage;
use laravel::http::client as http;
use laravel::model::create;
use laravel::storage;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::provider_replay::compared;

const FIXTURE: &str = include_str!("../fixtures/bank-logo-by-php.json");

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture parses")
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

fn bytes(value: &Value) -> Vec<u8> {
    STANDARD.decode(text(value)).expect("base64")
}

fn answering(case: &Value) -> http::HttpFake {
    if case["kind"] == "unreachable" {
        return http::fake().with("*", http::failed_connection());
    }
    let status = u16::try_from(case["status"].as_u64().expect("a status")).expect("a status");
    let mut response = http::response().status(status).body(bytes(&case["body"]));
    if let Some(content_type) = case["type"].as_str() {
        response = response.header("Content-Type", content_type);
    }

    http::fake().with("*", response)
}

/// The output without what each side's own libraries say of a picture they can't read or a server they
/// can't reach, and without the host of the disk's URL.
fn comparable(output: &str) -> String {
    let own_words = ["Downloaded file is not a valid image: ", "Failed to connect to URL: "];

    output
        .lines()
        .map(|line| match own_words.iter().find(|words| line.starts_with(**words)) {
            Some(words) => (*words).to_owned(),
            None => match line.strip_prefix("Stored at: ") {
                Some(url) => format!("Stored at: {}", path_of(url)),
                None => line.to_owned(),
            },
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn path_of(url: &str) -> &str {
    &url[url.find("/storage/").expect("a URL of the public disk")..]
}

fn picture(png: &[u8]) -> RgbaImage {
    image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .expect("a PNG")
        .into_rgba8()
}

/// The furthest apart two pictures of one size are in a channel, the colours as they show: a pixel
/// nobody sees may keep any colour.
fn distance(one: &RgbaImage, other: &RgbaImage) -> u32 {
    let shown = |[red, green, blue, alpha]: [u8; 4]| {
        [red, green, blue, 255].map(|channel| u32::from(channel) * u32::from(alpha) / 255)
    };

    one.pixels()
        .zip(other.pixels())
        .flat_map(|(one, other)| {
            shown(one.0)
                .into_iter()
                .zip(shown(other.0))
                .map(|(one, other)| one.abs_diff(other))
        })
        .max()
        .unwrap_or_default()
}

#[laravel::test]
async fn setting_a_logo_does_what_php_does(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let disk = storage::fake("public")?;
    let mut mismatches = Vec::new();

    for (number, case) in fixture["cases"].as_array().expect("cases").iter().enumerate() {
        let label = format!("{number} ({})", text(&case["kind"]));
        let bank = create!(Bank::factory() {
            id: text(&case["bank"]["id"]).parse::<Uuid>()?,
            name: text(&case["bank"]["name"]).to_owned(),
            logo: None,
            deleted_at: (case["bank"]["deleted"] == true).then(Timestamp::now),
        })
        .await?;
        let _http = answering(case);

        let result = app
            .command(&format!(
                "banks:set-logo {} {}",
                text(&case["argument"]),
                text(&fixture["url"])
            ))
            .await;

        let stored = format!("banks/logos/{}.png", bank.id);
        let stored = if disk.exists(&stored).await? {
            Some(picture(&disk.get(&stored).await?))
        } else {
            None
        };
        let expected = case["stored"].as_str().map(|_| picture(&bytes(&case["stored"])));
        let logo = Bank::find(bank.id).await?.and_then(|bank| bank.logo);
        compared(
            &label,
            &json!({
                "exit": result.exit_code(),
                "output": comparable(result.output()),
                "logo": logo.as_deref().map(path_of),
                "size": stored.as_ref().map(RgbaImage::dimensions),
            }),
            &json!({
                "exit": case["exit"],
                "output": comparable(text(&case["output"])),
                "logo": case["logo"],
                "size": expected.as_ref().map(RgbaImage::dimensions),
            }),
            &mut mismatches,
        );
        if let (Some(stored), Some(expected)) = (stored, expected) {
            let distance = distance(&stored, &expected);
            println!("{label} {:?} {distance}", expected.dimensions());
            if distance > 4 {
                mismatches.push(format!("{label}: the pictures are {distance} apart"));
            }
        }
    }

    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));

    Ok(())
}

#[laravel::test]
async fn asks_for_the_bank_and_the_url_it_is_not_given(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let disk = storage::fake("public")?;
    let bank = create!(Bank::factory() { logo: None }).await?;
    let case = fixture["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .find(|case| case["exit"] == 0)
        .expect("a logo that is stored");
    let _http = answering(case);

    app.command("banks:set-logo")
        .expects_question("Which bank UUID should the logo be set for?", bank.id.to_string())
        .expects_question("What is the image URL to download?", text(&fixture["url"]))
        .await
        .assert_successful();

    assert!(disk.exists(&format!("banks/logos/{}.png", bank.id)).await?);

    Ok(())
}

/// 35 bytes that declare 65,535 pixels a side: 17 GB decoded.
#[laravel::test]
async fn refuses_a_picture_too_large_to_decode(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let bank = create!(Bank::factory() { logo: None }).await?;
    let gif = b"GIF89a\xff\xff\xff\xff\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
    let _http = http::fake().with(
        "*",
        http::response().body(gif.to_vec()).header("Content-Type", "image/gif"),
    );

    app.command(&format!("banks:set-logo {} https://logos.test/logo.gif", bank.id))
        .await
        .assert_failed()
        .assert_output_contains("Downloaded file is not a valid image: Memory limit exceeded");

    assert!(!disk.exists(&format!("banks/logos/{}.png", bank.id)).await?);

    Ok(())
}

fn app_away_from_the_repository() -> Application {
    app::testing::configure()
        .with_env("APP_BASE_PATH", "/nonexistent")
        .create()
}

#[laravel::test(app = app_away_from_the_repository)]
async fn a_wrong_base_path_leaves_the_logo_alone(app: Application) -> laravel::Result<()> {
    let bank = create!(Bank::factory() { logo: "/storage/banks/logos/old.png" }).await?;

    app.command(&format!("banks:set-logo {} https://logos.test/logo.png", bank.id))
        .await
        .assert_failed()
        .assert_error_output_contains("check APP_BASE_PATH");

    let logo = Bank::find(bank.id).await?.and_then(|bank| bank.logo);
    assert_eq!(logo.as_deref(), Some("/storage/banks/logos/old.png"));

    Ok(())
}
