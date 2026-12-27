//! A month's shareable cards: drawn ahead of the screen (`CardRenderTest.php`), served from the
//! report and behind the public link (`SharedCardPageTest.php`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use app::enums::MonthlySummaryCard;
use app::models::{MonthlySummary, Space, User};
use app::services::cards;
use app::services::monthly_summary::card::{self, DISK};
use laravel::model::create;
use laravel::process::{self, Invocation};
use laravel::storage;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::support::chromium::{Drawn, chromium, renders};

/// The 20 pictures a full payload draws: five kinds by the two shapes a screen offers by two skins.
const EVERY_CARD: usize = 20;

async fn reader() -> laravel::Result<User> {
    create!(User::factory().onboarded() {}).await
}

async fn summary_of(user: &mut User, period: &str) -> laravel::Result<MonthlySummary> {
    let space = user.active_space().await?;
    create!(MonthlySummary::factory().sent() { user_id: user.id, space_id: space.id, period }).await
}

async fn sent_summary(user: &mut User) -> laravel::Result<MonthlySummary> {
    summary_of(user, "2026-08").await
}

fn drawn_html(drawn: &Drawn, path: &str) -> String {
    drawn
        .lock()
        .expect("the drawn cards")
        .iter()
        .find(|(drawn_path, _)| drawn_path == path)
        .map(|(_, html)| html.clone())
        .unwrap_or_else(|| panic!("{path} was not drawn"))
}

fn one_card() -> laravel::Result<cards::Page> {
    cards::Page::new(DISK, "cards/one.png".to_owned(), "<p>one</p>", 1080, 1350)
}

fn card_url(summary: &MonthlySummary, kind: &str, format: &str, theme: &str) -> String {
    format!("/summaries/{}/card/{kind}/{format}/{theme}", summary.id)
}

#[laravel::test]
async fn every_card_the_month_can_show_is_drawn_in_one_browser_run(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (chromium, drawn) = chromium();
    let summary = sent_summary(&mut reader().await?).await?;

    card::prepare(&summary, "en", false).await?;

    assert_eq!(renders(&chromium), 1);
    assert_eq!(drawn.lock().expect("the drawn cards").len(), EVERY_CARD);
    // The theme and the language are in the key, so the dark cut never overwrites the light one.
    disk.assert_exists(&format!(
        "monthly-summaries/{}/savings_rate-feed-light-en.png",
        summary.id
    ))
    .await;
    disk.assert_exists(&format!(
        "monthly-summaries/{}/savings_rate-feed-dark-en.png",
        summary.id
    ))
    .await;

    Ok(())
}

#[laravel::test]
async fn a_second_language_draws_a_second_set(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (chromium, drawn) = chromium();
    let summary = sent_summary(&mut reader().await?).await?;

    card::prepare(&summary, "en", false).await?;
    card::prepare(&summary, "es", false).await?;

    assert_eq!(renders(&chromium), 2);
    assert_eq!(drawn.lock().expect("the drawn cards").len(), EVERY_CARD * 2);
    disk.assert_exists(&format!(
        "monthly-summaries/{}/savings_rate-feed-light-es.png",
        summary.id
    ))
    .await;

    Ok(())
}

#[laravel::test]
async fn the_card_is_written_in_the_language_it_is_drawn_for(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let summary = sent_summary(&mut reader().await?).await?;

    card::prepare(&summary, "es", false).await?;

    let html = drawn_html(
        &drawn,
        &format!("monthly-summaries/{}/savings_rate-feed-light-es.png", summary.id),
    );
    assert!(html.contains("Tasa de ahorro"));
    assert!(html.contains("lang=\"es\""));
    assert!(!html.contains("Savings rate"));

    Ok(())
}

#[laravel::test]
async fn the_spending_split_flips_its_shades_on_a_dark_card(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let summary = sent_summary(&mut reader().await?).await?;

    card::prepare(&summary, "en", false).await?;

    // #d4d4d8 belongs to the dark ramp alone and #52525b to the light one.
    let light = drawn_html(
        &drawn,
        &format!("monthly-summaries/{}/spending_split-feed-light-en.png", summary.id),
    );
    let dark = drawn_html(
        &drawn,
        &format!("monthly-summaries/{}/spending_split-feed-dark-en.png", summary.id),
    );
    assert!(light.contains("#52525b") && !light.contains("#d4d4d8"));
    assert!(dark.contains("#d4d4d8") && !dark.contains("#52525b"));

    Ok(())
}

#[laravel::test]
async fn chromium_gets_a_writable_home(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (chromium, _) = chromium();
    let summary = sent_summary(&mut reader().await?).await?;

    card::prepare(&summary, "en", false).await?;

    let ran = chromium.ran();
    let home = ran[0]
        .env("HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(Into::into))
        .expect("a home");
    let probe = home.join(format!(".wm-test-probe-{}", laravel::str::uuid()));
    assert!(std::fs::write(&probe, "").is_ok(), "{} is writable", home.display());
    let _ = std::fs::remove_file(probe);

    Ok(())
}

/// Playwright looks for its browsers under `$HOME`, so one that works must not move.
#[laravel::test]
async fn chromium_keeps_a_home_it_can_write_to(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (chromium, _) = chromium();

    cards::shoot(vec![one_card()?]).await?;

    assert_eq!(chromium.ran()[0].env("HOME"), None);

    Ok(())
}

#[laravel::test]
async fn the_scratch_files_of_a_card_are_cleared_up(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let scratch: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let seen = Arc::clone(&scratch);
    let _chromium = process::fake().with("*", move |process: &Invocation| {
        let manifest = PathBuf::from(process.arguments().last().expect("a manifest"));
        let jobs: Value =
            serde_json::from_str(&std::fs::read_to_string(&manifest).expect("the manifest")).expect("JSON");
        let [html, png] = ["html", "png"].map(|file| PathBuf::from(jobs[0][file].as_str().expect("a path")));
        assert!(html.is_file());
        std::fs::write(&png, "png").expect("the PNG");
        seen.lock().expect("the files").extend([manifest, html, png]);

        process::result()
    });

    cards::shoot(vec![one_card()?]).await?;

    let scratch = scratch.lock().expect("the files");
    assert_eq!(scratch.len(), 3);
    for file in scratch.iter() {
        assert!(!file.exists(), "{}", file.display());
    }

    Ok(())
}

#[laravel::test]
async fn a_failed_render_says_how_many_cards_it_missed(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let _chromium = process::fake().with("*", process::result().error_output("chromium died"));

    let error = cards::shoot(vec![one_card()?]).await.expect_err("no picture");

    assert_eq!(
        error.to_string(),
        "Card render failed for 1 of 1 card(s): chromium died"
    );

    Ok(())
}

#[laravel::test]
async fn an_already_drawn_card_is_left_alone(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (chromium, _) = chromium();
    let summary = sent_summary(&mut reader().await?).await?;

    card::prepare(&summary, "en", false).await?;
    card::prepare(&summary, "en", false).await?;

    assert_eq!(renders(&chromium), 1);

    Ok(())
}

#[laravel::test]
async fn the_earlier_months_cards_are_thrown_away(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let mut user = reader().await?;
    let previous = summary_of(&mut user, "2026-07").await?;
    let current = summary_of(&mut user, "2026-08").await?;
    let other = summary_of(&mut reader().await?, "2026-07").await?;
    let other_space = create!(Space::factory() {}).await?;
    let in_other_space =
        create!(MonthlySummary::factory() { user_id: user.id, space_id: other_space.id, period: "2026-07" }).await?;
    let picture = |summary: &MonthlySummary| format!("monthly-summaries/{}/streak-feed-light-en.png", summary.id);
    for summary in [&previous, &other, &in_other_space] {
        storage::disk(DISK)?.put(&picture(summary), "png").await?;
    }

    card::prepare(&current, "en", false).await?;

    disk.assert_missing(&picture(&previous)).await;
    disk.assert_exists(&picture(&other)).await;
    disk.assert_exists(&picture(&in_other_space)).await;
    disk.assert_exists(&picture(&current)).await;

    Ok(())
}

#[laravel::test]
async fn there_is_no_public_page_until_the_owner_makes_one(app: Application) -> laravel::Result<()> {
    let summary = sent_summary(&mut reader().await?).await?;
    assert!(summary.share_token.is_none());

    app.get(format!("/s/{}", "a".repeat(48))).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_public_page_serves_the_card_and_a_way_back_and_asks_not_to_be_indexed(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let mut user = create!(User::factory().onboarded() { name: "Aurora Nakamura" }).await?;
    let mut summary = sent_summary(&mut user).await?;
    let token = summary.mint_share_token().await?;
    let picture = storage::disk(DISK)?
        .url(&format!(
            "monthly-summaries/{}/savings_rate-feed-light-en.png",
            summary.id
        ))
        .await?;

    let response = app.get(format!("/s/{token}")).await;

    response
        .assert_ok()
        .assert_header("x-robots-tag", "noindex, nofollow")
        .assert_see("og:image")
        .assert_see(&picture)
        .assert_see("whisper.money");
    // A percentage and a link: no name, no amount, no breakdown.
    let page = response.text();
    assert!(!page.contains("Aurora Nakamura"));
    assert!(!page.contains("160,223"));
    assert!(!page.contains("Trip to Japan"));

    Ok(())
}

#[laravel::test]
async fn the_public_page_stops_resolving_once_the_link_is_revoked(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let mut summary = sent_summary(&mut reader().await?).await?;
    let token = summary.mint_share_token().await?;

    app.get(format!("/s/{token}")).await.assert_ok();
    summary.revoke_share_token().await?;

    app.get(format!("/s/{token}")).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_card_is_drawn_in_the_owners_language_whatever_the_visitor_reads_in(
    app: Application,
) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, drawn) = chromium();
    let mut owner = create!(User::factory().onboarded() { locale: Some("es".to_owned()) }).await?;
    let mut summary = sent_summary(&mut owner).await?;
    let token = summary.mint_share_token().await?;

    app.get(format!("/s/{token}"))
        .header("accept-language", "fr")
        .await
        .assert_ok();

    let drawn = drawn.lock().expect("the drawn cards");
    assert_eq!(drawn.len(), 1);
    assert!(drawn[0].0.ends_with("-es.png"), "{}", drawn[0].0);

    Ok(())
}

#[laravel::test]
async fn one_reader_never_gets_another_readers_card(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let summary = sent_summary(&mut reader().await?).await?;

    app.get(card_url(&summary, "savings_rate", "feed", "light"))
        .acting_as(&reader().await?)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_card_is_painted_inside_the_screen_and_saved_on_download(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let mut user = reader().await?;
    let summary = sent_summary(&mut user).await?;

    app.get(format!(
        "{}?preview=1",
        card_url(&summary, "savings_rate", "feed", "light")
    ))
    .acting_as(&user)
    .await
    .assert_ok()
    .assert_header("content-type", "image/png")
    .assert_header("content-disposition", "inline; filename=savings_rate-feed-light-en.png")
    .assert_header_contains("cache-control", "max-age=300");

    for theme in ["light", "dark"] {
        app.get(card_url(&summary, "savings_rate", "story", theme))
            .acting_as(&user)
            .await
            .assert_ok()
            .assert_download(&format!("whisper-money-2026-08-savings_rate-story-{theme}.png"));
    }

    Ok(())
}

#[laravel::test]
async fn a_shape_skin_or_kind_the_month_does_not_have_is_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (chromium, _) = chromium();
    let mut user = reader().await?;
    let summary = sent_summary(&mut user).await?;
    let space = user.active_space().await?;
    let without_goal = create!(MonthlySummary::factory().sent() {
        user_id: user.id,
        space_id: space.id,
        payload: json!({ "currency": "EUR", "has_history": true, "goal": null }),
    })
    .await?;

    for url in [
        card_url(&summary, "savings_rate", "billboard", "light"),
        card_url(&summary, "savings_rate", "feed", "sepia"),
        card_url(&summary, "vibes", "feed", "light"),
        // The link preview shape: no screen offers it, so nothing starts a browser for it.
        card_url(&summary, MonthlySummaryCard::SavingsRate.as_str(), "wide", "light"),
        // A hand-typed URL would otherwise draw "0.0% of  already saved" for a reader with no goals.
        card_url(&without_goal, "savings_goal", "feed", "light"),
    ] {
        app.get(&url).acting_as(&user).await.assert_not_found();
    }
    assert_eq!(renders(&chromium), 0);

    Ok(())
}
