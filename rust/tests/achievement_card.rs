//! The shareable medal (`GET /progress/medal/{medal}/{format}/{theme}`), ported from
//! `tests/Feature/Achievements/AchievementCardTest.php`.
//!
//! Chromium is faked as PHP's test fakes it: a file is written where each job asked for its PNG,
//! and the HTML it was handed is kept as it goes past, which is where the copy inside a card can be
//! read without decoding a picture.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use app::models::{Achievement, User};
use app::services::achievements::card::DISK;
use app::services::achievements::catalog::ALL;
use app::services::achievements::medal::pictogram_names;
use app::services::cards::SCRIPT;
use laravel::model::{create, update};
use laravel::process::{self, Invocation, ProcessFake};
use laravel::storage;
use laravel::testing::prelude::*;
use serde_json::Value;

/// What the faked browser was handed: each card's path on the disk and its HTML.
type Drawn = Arc<Mutex<Vec<(String, String)>>>;

fn chromium() -> (ProcessFake, Drawn) {
    let drawn: Drawn = Arc::default();
    let seen = Arc::clone(&drawn);
    let fake = process::fake().with("*", move |process: &Invocation| {
        let manifest = process.arguments().last().expect("a manifest");
        let jobs: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(manifest).expect("the manifest")).expect("a JSON manifest");
        for job in jobs {
            let html = std::fs::read_to_string(job["html"].as_str().expect("an HTML file")).expect("the HTML");
            std::fs::write(job["png"].as_str().expect("a PNG path"), "png").expect("the PNG");
            seen.lock()
                .expect("the drawn cards")
                .push((job["path"].as_str().expect("a path").to_owned(), html));
        }

        process::result()
    });

    (fake, drawn)
}

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

async fn medal_owner() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR" }).await
}

async fn earned(user: &User, key: &str) -> laravel::Result<Achievement> {
    create!(Achievement::factory() { user_id: user.id, key }).await
}

fn card_url(medal: &str, format: &str, theme: &str) -> String {
    format!("/progress/medal/{medal}/{format}/{theme}")
}

/// The HTML the one card in this test was drawn from.
fn drawn_card(drawn: &Drawn) -> String {
    let drawn = drawn.lock().expect("the drawn cards");
    assert_eq!(drawn.len(), 1, "one card drawn");

    drawn[0].1.clone()
}

/// Only the words a reader would see on the card: the stylesheet is full of `50%`.
fn drawn_card_text(drawn: &Drawn) -> String {
    let html = drawn_card(drawn);
    let body = html.rsplit("</style>").next().unwrap_or_default();
    let mut text = String::new();
    let mut in_tag = false;
    for character in body.chars() {
        match character {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(character),
            _ => {}
        }
    }

    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn renders(fake: &ProcessFake) -> usize {
    fake.ran()
        .iter()
        .filter(|process| {
            process
                .arguments()
                .iter()
                .any(|argument| argument.to_string_lossy().ends_with(SCRIPT))
        })
        .count()
}

#[laravel::test]
async fn serves_an_earned_medal_in_both_shapes_and_skins_at_the_networks_sizes(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;

    for (format, theme, width, height) in [
        ("feed", "light", 1080, 1350),
        ("feed", "dark", 1080, 1350),
        ("story", "light", 1080, 1920),
        ("story", "dark", 1080, 1920),
    ] {
        drawn.lock().expect("the drawn cards").clear();

        app.get(card_url("streaks.2", format, theme))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_header("content-type", "image/png");

        let html = drawn_card(&drawn);
        assert!(html.contains(&format!("width: {width}px")), "{format} {theme}");
        assert!(html.contains(&format!("height: {height}px")), "{format} {theme}");
    }

    Ok(())
}

#[laravel::test]
async fn refuses_a_shape_the_medal_card_is_not_designed_for(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;

    app.get(card_url("streaks.2", "wide", "light"))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn will_not_hand_out_a_medal_the_reader_has_not_earned(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;

    app.get(card_url("net_worth.7", "feed", "light"))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn will_not_hand_out_somebody_elses_medal(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let owner = medal_owner().await?;
    earned(&owner, "streaks.2").await?;

    app.get(card_url("streaks.2", "feed", "light"))
        .acting_as(&medal_owner().await?)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn writes_the_amount_on_a_money_medal_by_default(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let user = medal_owner().await?;
    earned(&user, "monthly_saving.1").await?;

    app.get(card_url("monthly_saving.1", "feed", "light"))
        .acting_as(&user)
        .await
        .assert_ok();

    // A milestone is a round number, so it is written without decimals.
    let html = drawn_card(&drawn);
    assert!(html.contains('€'));
    assert!(!html.contains(",00"));

    Ok(())
}

#[laravel::test]
async fn leaves_the_amount_off_when_the_reader_asks_it_to(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let user = medal_owner().await?;
    earned(&user, "monthly_saving.1").await?;

    app.get(format!("{}?amount=0", card_url("monthly_saving.1", "feed", "light")))
        .acting_as(&user)
        .await
        .assert_ok();

    let html = drawn_card(&drawn);
    assert!(!html.contains('€'));
    assert!(html.contains("Saved in a month"));

    Ok(())
}

#[laravel::test]
async fn keeps_a_figure_that_was_never_an_amount_whatever_the_amount_flag_says(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let user = medal_owner().await?;
    create!(Achievement::factory() { user_id: user.id, key: "savings_rate.1", value: None, currency_code: None })
        .await?;

    app.get(format!("{}?amount=0", card_url("savings_rate.1", "feed", "light")))
        .acting_as(&user)
        .await
        .assert_ok();

    assert!(drawn_card(&drawn).contains("20"));

    Ok(())
}

#[laravel::test]
async fn never_writes_the_share_of_members_on_the_card(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;

    app.get(card_url("streaks.2", "feed", "light"))
        .acting_as(&user)
        .await
        .assert_ok();

    let text = drawn_card_text(&drawn);
    assert!(text.contains("Uncommon"));
    assert!(!text.contains('%'));

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn badges_the_card_of_a_reader_on_the_paid_plan(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let user = User::factory().onboarded().subscribed("active").create().await?;
    earned(&user, "streaks.2").await?;

    app.get(card_url("streaks.2", "feed", "light"))
        .acting_as(&user)
        .await
        .assert_ok();

    assert!(drawn_card_text(&drawn).contains("Standard member"));

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn leaves_the_badge_off_a_free_readers_card(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;

    app.get(card_url("streaks.2", "feed", "light"))
        .acting_as(&user)
        .await
        .assert_ok();

    assert!(!drawn_card_text(&drawn).contains("Standard member"));

    Ok(())
}

#[laravel::test]
async fn draws_a_fresh_picture_when_the_reader_changes_language(app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let mut user = medal_owner().await?;
    earned(&user, "streaks.2").await?;

    for locale in ["en", "es"] {
        update!(user {
            locale: Some(locale.to_owned())
        })
        .await?;
        app.get(card_url("streaks.2", "feed", "light"))
            .acting_as(&user)
            .await
            .assert_ok();
    }

    let paths: Vec<String> = drawn
        .lock()
        .expect("the drawn cards")
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(paths.len(), 2);
    assert!(paths.iter().any(|path| path.contains("-light-en")));
    assert!(paths.iter().any(|path| path.contains("-light-es")));
    for path in &paths {
        disk.assert_exists(path).await;
    }

    Ok(())
}

#[laravel::test]
async fn draws_each_cut_once_and_serves_the_rest_off_the_disk(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (chromium, _) = chromium();
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;
    let url = card_url("streaks.2", "feed", "light");

    for _ in 0..2 {
        app.get(&url).acting_as(&user).await.assert_ok();
    }
    assert_eq!(renders(&chromium), 1);

    // Hiding the amount is a different picture, so it is a different file.
    app.get(format!("{url}?amount=0")).acting_as(&user).await.assert_ok();
    assert_eq!(renders(&chromium), 2);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn draws_the_badged_and_the_unbadged_cut_as_two_different_files(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (chromium, drawn) = chromium();
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;
    let url = card_url("streaks.2", "feed", "light");

    app.get(&url).acting_as(&user).await.assert_ok();
    create!(app::models::Subscription {
        user_id: user.id,
        r#type: "default",
        stripe_id: "sub_test123",
        stripe_status: "active",
        stripe_price: Some("price_test123".to_owned()),
    })
    .await?;
    app.get(&url).acting_as(&user).await.assert_ok();

    assert_eq!(renders(&chromium), 2);
    let badged = drawn
        .lock()
        .expect("the drawn cards")
        .iter()
        .filter(|(path, _)| path.ends_with("-standard.png"))
        .count();
    assert_eq!(badged, 1);

    Ok(())
}

#[laravel::test]
async fn strikes_the_medal_in_the_metal_of_its_tier(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    for (key, metals) in [
        ("transactions.1", vec!["oklch(0.60 0.13 38)"]),
        ("streaks.2", vec!["oklch(0.73 0.014 254)"]),
        ("streaks.3", vec!["oklch(0.79 0.155 86)"]),
        // Obsidian is the only tier with a second metal: the dark face and the gold crown.
        ("streaks.4", vec!["oklch(0.255 0.015 266)", "oklch(0.79 0.155 86)"]),
    ] {
        drawn.lock().expect("the drawn cards").clear();
        let user = medal_owner().await?;
        earned(&user, key).await?;

        app.get(card_url(key, "feed", "light"))
            .acting_as(&user)
            .await
            .assert_ok();

        let html = drawn_card(&drawn);
        for metal in metals {
            assert!(html.contains(metal), "{key}: {metal}");
        }
    }

    Ok(())
}

#[test]
fn can_draw_every_pictogram_the_catalog_asks_for() {
    let drawable: HashSet<&str> = pictogram_names().collect();
    let missing: Vec<&str> = ALL
        .iter()
        .map(|definition| definition.icon)
        .filter(|icon| !drawable.contains(icon))
        .collect();

    assert!(missing.is_empty(), "no pictogram for {missing:?}");
}

#[laravel::test]
async fn keeps_the_picture_off_any_disk_the_web_serves_without_asking(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let user = medal_owner().await?;
    earned(&user, "monthly_saving.1").await?;

    app.get(card_url("monthly_saving.1", "feed", "light"))
        .acting_as(&user)
        .await
        .assert_ok();

    assert_ne!(DISK, "public");
    let path = drawn.lock().expect("the drawn cards")[0].0.clone();
    assert!(storage::disk(DISK)?.exists(&path).await?);

    Ok(())
}

#[laravel::test]
async fn answers_503_when_the_browser_draws_nothing(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let _chromium = process::fake().with("*", process::result().exit_code(1).error_output("Chromium crashed"));
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;

    app.get(card_url("streaks.2", "feed", "light"))
        .acting_as(&user)
        .await
        .assert_status(503);

    Ok(())
}

#[laravel::test]
async fn paints_the_preview_and_downloads_the_rest(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let user = medal_owner().await?;
    earned(&user, "streaks.2").await?;
    let url = card_url("streaks.2", "story", "dark");

    app.get(format!("{url}?preview=1"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_header("cache-control", "max-age=300, private")
        .assert_header("content-type", "image/png");

    app.get(url).acting_as(&user).await.assert_ok().assert_header(
        "content-disposition",
        "attachment; filename=whisper-money-streaks-2-story-dark.png",
    );

    Ok(())
}
