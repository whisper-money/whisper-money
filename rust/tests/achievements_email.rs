//! The message a sweep sends (`App\Mail\Drip\AchievementsEmail`), ported from
//! `tests/Feature/Achievements/AchievementEmailTest.php`, the job that sends it and the awarder that
//! queues it; `cross_check` replays PHP's over random readers.
//!
//! PHP names a picture `<medal>.png` in the HTML and Symfony swaps it for a generated content ID
//! as it sends; here the content ID is the medal's key with dashes ([`AchievementsEmail::content_id`]).
//!
//! Chromium is faked as PHP's tests fake it, a file written where each job asked for its PNG:
//! what is under test is which pictures the email carries and how, not that a screenshot works.

mod support;

#[path = "achievements_email/cross_check.rs"]
mod cross_check;

use app::jobs::drip::SendAchievementsEmailJob;
use app::mail::drip::AchievementsEmail;
use app::models::{Achievement, User, UserSetting};
use app::services::achievements::awarder;
use app::services::achievements::card::DISK;
use app::services::achievements::catalog::ALL;
use laravel::mail::{self, Email};
use laravel::model::{create, update};
use laravel::process;
use laravel::queue;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use regex::Regex;
use support::chromium::chromium;
use support::logs::Logs;

async fn reader() -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", locale: Some("en".to_owned()) }).await
}

/// The email for `keys`, earned by `user` (a fresh reader when none).
async fn announcement(keys: &[&str], user: Option<User>) -> laravel::Result<Email> {
    let user = match user {
        Some(user) => user,
        None => reader().await?,
    };
    let mut medals = Vec::new();
    for key in keys {
        medals.push(create!(Achievement::factory() { user_id: user.id, key: *key }).await?);
    }

    mail::render(AchievementsEmail::new(user, &medals).await?)
}

/// The medal grid on its own, so a count of rows or cells is a count of medals.
fn medal_grid(html: &str) -> String {
    Regex::new(r#"(?s)<table class="medals".*?</table>"#)
        .expect("a pattern")
        .find(html)
        .map(|grid| grid.as_str().to_owned())
        .unwrap_or_default()
}

fn html(email: &Email) -> &str {
    email.html().unwrap_or_default()
}

#[laravel::test]
async fn carries_a_picture_of_every_medal_it_announces(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();

    let email = announcement(&["streaks.2", "transactions.1"], None).await?;

    assert!(html(&email).contains("cid:streaks-2-png"));
    assert!(html(&email).contains("cid:transactions-1-png"));
    // Light and 4:5, the shape the share dialog and the public page already use.
    let files: Vec<String> = disk.all_files("").try_collect().await?;
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files.iter().all(|file| file.contains("-feed-light-en")), "{files:?}");

    Ok(())
}

#[laravel::test]
async fn lays_the_medals_out_two_to_a_row_every_card_the_same_width(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();

    let grid = medal_grid(html(&announcement(&["visits.1", "visits.2", "visits.3"], None).await?));

    assert_eq!(grid.matches("width: 50%").count(), 3);
    assert_eq!(grid.matches("<tr>").count(), 2);

    Ok(())
}

#[laravel::test]
async fn centres_a_lone_medal_rather_than_leaving_half_a_row_empty(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();

    let grid = medal_grid(html(&announcement(&["visits.1"], None).await?));

    assert!(grid.contains("align=\"center\""));
    assert!(!grid.contains("width: 50%"));

    Ok(())
}

#[laravel::test]
async fn links_to_the_progress_screen(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();

    assert!(html(&announcement(&["streaks.2"], None).await?).contains("utm_content=progress"));

    Ok(())
}

#[laravel::test]
async fn still_names_every_medal_for_a_reader_whose_client_blocks_images(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();

    let email = announcement(&["streaks.2"], None).await?;

    let text = email.text().unwrap_or_default();
    assert!(text.contains("Saving streak"), "{text}");
    assert!(!text.contains("cid:"), "{text}");

    Ok(())
}

#[laravel::test]
async fn stops_short_of_mailing_a_whole_history_as_pictures(_app: Application) -> laravel::Result<()> {
    let disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();

    let email = announcement(&["visits.1", "visits.2", "visits.3", "visits.4", "visits.5"], None).await?;

    assert!(html(&email).contains("cid:visits-3-png"));
    assert!(!html(&email).contains("cid:visits-4-png"));
    assert_eq!(disk.all_files("").try_collect::<Vec<String>>().await?.len(), 3);
    // The list is the message, so it keeps the medals the pictures dropped.
    assert_eq!(html(&email).matches("<li").count(), 5);

    Ok(())
}

#[laravel::test]
async fn shows_the_card_inside_the_message_rather_than_attaching_a_file(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();

    let email = announcement(&["streaks.2"], None).await?;

    // Inline, as Symfony makes it because the HTML asks for it by name.
    let pictures: Vec<_> = email
        .attachments()
        .iter()
        .map(|picture| (picture.content_id(), picture.file_name(), picture.mime_type()))
        .collect();
    assert_eq!(pictures, [(Some("streaks-2-png"), "streaks.2.png", "image/png")]);

    Ok(())
}

#[laravel::test]
async fn goes_out_without_the_pictures_when_the_browser_cannot_draw_them(_app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let _chromium = process::fake().with("*", process::result().exit_code(1).error_output("no browser"));
    let logs = Logs::capture();

    let email = announcement(&["streaks.2"], None).await?;

    assert!(!html(&email).contains("cid:"));
    assert!(email.text().unwrap_or_default().contains("Saving streak"));
    assert!(email.attachments().is_empty());
    // No grid where the pictures would have gone.
    assert_eq!(medal_grid(html(&email)), "");
    assert_eq!(logs.reported().len(), 1, "{:?}", logs.reported());

    Ok(())
}

#[laravel::test]
async fn announces_the_days_medals_once_however_often_the_job_runs(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake(DISK)?;
    let (_chromium, _) = chromium();
    let fake = mail::fake();
    let user = reader().await?;
    let medal = create!(Achievement::factory() { user_id: user.id, key: "streaks.2" }).await?;

    for _ in 0..2 {
        app.job(SendAchievementsEmailJob {
            user: user.clone(),
            achievement_ids: vec![medal.id],
        })
        .await
        .assert_succeeded();
    }

    fake.assert_queued_times::<AchievementsEmail>(1);

    Ok(())
}

#[laravel::test]
async fn sends_nothing_once_every_medal_it_named_is_gone(app: Application) -> laravel::Result<()> {
    let fake = mail::fake();
    let user = reader().await?;
    let medal = create!(Achievement::factory() { user_id: user.id, key: "streaks.2" }).await?;
    let medal_id = medal.id;
    medal.delete().await?;

    app.job(SendAchievementsEmailJob {
        user,
        achievement_ids: vec![medal_id],
    })
    .await
    .assert_succeeded();

    fake.assert_nothing_sent();
    assert!(fake.queued::<AchievementsEmail>().is_empty());

    Ok(())
}

#[laravel::test]
async fn a_visit_run_queues_the_email_unless_the_reader_switched_it_off(_app: Application) -> laravel::Result<()> {
    for wanted in [true, false] {
        let queue = queue::fake();
        let mut user = reader().await?;
        create!(UserSetting {
            user_id: user.id,
            notify_achievements: wanted
        })
        .await?;
        // The sweep has been through them once already.
        create!(Achievement::factory() { user_id: user.id, key: "streaks.2" }).await?;
        update!(user {
            visit_streak: 7,
            longest_visit_streak: 7,
            last_active_at: Some(laravel::now().timestamp()),
        })
        .await?;

        let recorded = awarder::award_visit_runs(&mut user).await?;

        assert_eq!(recorded.len(), 2);
        let pushed = queue.pushed::<SendAchievementsEmailJob>();
        assert_eq!(pushed.len(), usize::from(wanted), "notify_achievements = {wanted}");
    }

    Ok(())
}

/// The content ID spells a medal's key with dashes, so no two keys may differ only there.
#[test]
fn every_medal_has_a_content_id_of_its_own() {
    let ids: std::collections::HashSet<String> = ALL
        .iter()
        .map(|definition| AchievementsEmail::content_id(definition.key))
        .collect();

    assert_eq!(ids.len(), ALL.len());
}
