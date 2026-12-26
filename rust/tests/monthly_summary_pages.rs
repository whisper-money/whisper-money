//! The monthly summary screens: the history, one month's report with its medals and cards, the
//! public link, and the dashboard notice (`MonthlySummaryPagesTest.php`,
//! `MonthlySummaryAchievementsTest.php` and the app half of `SharedCardPageTest.php`).

use app::models::{Achievement, Category, MonthlySummary, Transaction, User};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::Value;

/// March 10, 2026: the summary the factory makes is February's.
fn in_march(app: &Application) {
    app.travel_to("2026-03-10T09:00:00Z".parse::<Timestamp>().unwrap());
}

async fn reader(locale: &str) -> laravel::Result<User> {
    create!(User::factory().onboarded() { currency_code: "EUR", locale: Some(locale.to_owned()) }).await
}

async fn summary_of(user: &mut User, period: Option<&str>) -> laravel::Result<MonthlySummary> {
    let space = user.active_space().await?;
    match period {
        Some(period) => {
            create!(MonthlySummary::factory().sent() { user_id: user.id, space_id: space.id, period }).await
        }
        None => create!(MonthlySummary::factory().sent() { user_id: user.id, space_id: space.id }).await,
    }
}

async fn reader_with_summary(app: &Application) -> laravel::Result<(User, MonthlySummary)> {
    in_march(app);
    let mut user = reader("en").await?;
    let summary = summary_of(&mut user, None).await?;

    Ok((user, summary))
}

/// The dashboard notice, as the page's deferred follow-up request brings it.
async fn dashboard_notice(app: &Application, user: &User) -> Value {
    let mut notice = Value::Null;
    app.get("/dashboard")
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia()
        .missing("monthlySummary")
        .load_deferred_props()
        .await
        .satisfies("monthlySummary", |prop: Value| {
            notice = prop;
            true
        });

    notice
}

/// The report screen's props.
async fn report_props(app: &Application, user: &User, summary: &MonthlySummary) -> Value {
    let response = app.get(format!("/summaries/{}", summary.id)).acting_as(user).await;
    let page = response.assert_ok().assert_inertia();
    page.component("monthly-summaries/show");

    Value::Object(page.page().props.clone())
}

/// The medals block flattened to text, titles and lines.
fn medals_text(props: &Value) -> String {
    props["achievements"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| {
            std::iter::once(group["title"].as_str().unwrap_or_default().to_owned()).chain(
                group["lines"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|line| line.as_str().unwrap_or_default().to_owned()),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn award(user: &mut User, keys: &[&str], on: laravel::time::civil::Date) -> laravel::Result<()> {
    let space = user.active_space().await?;
    for key in keys {
        create!(Achievement::factory().key(key) { user_id: user.id, space_id: space.id, achieved_on: on }).await?;
    }

    Ok(())
}

#[laravel::test]
async fn the_history_lists_the_months_that_were_sent(app: Application) -> laravel::Result<()> {
    let (mut user, summary) = reader_with_summary(&app).await?;
    let space = user.active_space().await?;
    create!(MonthlySummary::factory() { user_id: user.id, space_id: space.id, period: "2026-01" }).await?;
    summary_of(&mut user, Some("2025-12")).await?;

    app.get("/summaries")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("monthly-summaries/index")
        .satisfies("summaries", |rows: Vec<Value>| {
            rows.len() == 2
                && rows[0]["period"] == summary.period
                && rows[1]["period"] == "2025-12"
                && rows[0]["card"] == "savings_rate"
                && rows[0]["shared"] == false
                && rows[0]["payload"]["goal"]["name"] == "Trip to Japan"
        });

    Ok(())
}

#[laravel::test]
async fn the_report_shows_the_month_with_its_figures_and_every_card(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_summary(&app).await?;

    let props = report_props(&app, &user, &summary).await;

    assert_eq!(props["summary"]["period"], "2026-02");
    assert_eq!(props["report"]["monthName"], "February");
    assert_eq!(props["report"]["monthLabel"], "February 2026");
    assert_eq!(
        props["report"]["headline"],
        "You saved 35.5% of what you earned in February."
    );
    assert_eq!(
        props["report"]["lede"],
        "5 months in a row in the black, and the best of them."
    );
    assert_eq!(
        props["report"]["rows"][0]["text"],
        "Your net worth is <strong>€160,223.05</strong>, <strong>€3,165.00</strong> more than when January closed."
    );
    let cards = props["cards"].as_array().unwrap();
    assert_eq!(cards[0]["card"], "savings_rate");
    assert_eq!(cards[0]["chosen"], true);
    assert!(cards[0]["preview"].as_str().unwrap().ends_with(&format!(
        "/summaries/{}/card/savings_rate/feed/light?preview=1",
        summary.id
    )));
    assert!(cards[0].get("themes").is_none());
    assert!(cards.len() > 1 && cards[1..].iter().all(|card| card["chosen"] == false));
    assert_eq!(props["shareUrl"], Value::Null);
    assert_eq!(props["analysis"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_report_titles_the_month_because_the_label_is_read_as_one(app: Application) -> laravel::Result<()> {
    in_march(&app);
    let mut user = reader("es").await?;
    update!(user {
        format_locale: Some("es-ES".to_owned())
    })
    .await?;
    let summary = summary_of(&mut user, None).await?;

    let props = report_props(&app, &user, &summary).await;

    assert_eq!(props["report"]["monthLabel"], "Febrero 2026");
    assert_eq!(props["report"]["monthName"], "febrero");
    // The amounts follow the reader's region.
    assert!(
        props["report"]["rows"][0]["text"]
            .as_str()
            .unwrap()
            .contains("160.223,05\u{202F}€")
    );

    Ok(())
}

#[laravel::test]
async fn one_reader_never_sees_another_readers_month(app: Application) -> laravel::Result<()> {
    let (_, summary) = reader_with_summary(&app).await?;
    let stranger = reader("en").await?;

    app.get(format!("/summaries/{}", summary.id))
        .acting_as(&stranger)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_owner_mints_and_revokes_the_public_link(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_summary(&app).await?;
    let stranger = reader("en").await?;

    app.post(format!("/summaries/{}/share", summary.id))
        .acting_as(&stranger)
        .await
        .assert_not_found();
    app.post(format!("/summaries/{}/share", summary.id))
        .acting_as(&user)
        .await
        .assert_redirect();
    let mut minted = MonthlySummary::find(summary.id).await?.unwrap();
    let token = minted.share_token.clone().unwrap();
    assert_eq!(token.len(), 48);
    assert_eq!(minted.mint_share_token().await?, token);
    let props = report_props(&app, &user, &minted).await;
    assert!(props["shareUrl"].as_str().unwrap().ends_with(&format!("/s/{token}")));

    app.delete(format!("/summaries/{}/share", summary.id))
        .acting_as(&user)
        .await
        .assert_redirect();
    let revoked = MonthlySummary::find(summary.id).await?.unwrap();
    assert!(revoked.share_token.is_none() && revoked.shared_at.is_none());

    Ok(())
}

#[laravel::test]
async fn the_dashboard_offers_the_newest_summary_and_only_that_one(app: Application) -> laravel::Result<()> {
    let (mut user, _) = reader_with_summary(&app).await?;
    summary_of(&mut user, Some("2026-01")).await?;

    let notice = dashboard_notice(&app, &user).await;

    assert_eq!(notice["monthLabel"], "February");
    assert_eq!(notice["headline"], "You saved 35.5% of what you earned in February.");

    Ok(())
}

#[laravel::test]
async fn the_notice_goes_away_for_good_once_dismissed(app: Application) -> laravel::Result<()> {
    let (user, summary) = reader_with_summary(&app).await?;
    let stranger = reader("en").await?;

    app.post(format!("/summaries/{}/dismiss", summary.id))
        .acting_as(&stranger)
        .await
        .assert_not_found();
    assert!(MonthlySummary::find(summary.id).await?.unwrap().dismissed_at.is_none());

    app.post(format!("/summaries/{}/dismiss", summary.id))
        .acting_as(&user)
        .await
        .assert_no_content();

    assert!(MonthlySummary::find(summary.id).await?.unwrap().dismissed_at.is_some());
    assert_eq!(dashboard_notice(&app, &user).await, Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_dismissed_month_is_not_replaced_by_an_older_one(app: Application) -> laravel::Result<()> {
    in_march(&app);
    let mut user = reader("en").await?;
    let mut newest = summary_of(&mut user, None).await?;
    newest.dismiss().await?;
    summary_of(&mut user, Some("2026-01")).await?;

    assert_eq!(dashboard_notice(&app, &user).await, Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_next_month_is_offered_after_the_previous_one_was_dismissed(app: Application) -> laravel::Result<()> {
    in_march(&app);
    let mut user = reader("en").await?;
    let mut older = summary_of(&mut user, Some("2026-01")).await?;
    older.dismiss().await?;
    summary_of(&mut user, None).await?;

    assert_eq!(dashboard_notice(&app, &user).await["monthLabel"], "February");

    Ok(())
}

#[laravel::test]
async fn the_report_remembers_only_the_medals_its_month_earned(app: Application) -> laravel::Result<()> {
    let (mut user, summary) = reader_with_summary(&app).await?;
    award(&mut user, &["streaks.1", "hygiene.5", "visits.1"], date(2026, 2, 1)).await?;
    award(&mut user, &["safety.1"], date(2026, 1, 1)).await?;

    let props = report_props(&app, &user, &summary).await;
    let text = medals_text(&props);

    assert_eq!(props["achievements"][0]["title"], "What you unlocked in February");
    assert!(text.contains("Saving streak"));
    assert!(text.contains("3 months"));
    assert!(text.contains("3 days"));
    assert!(text.contains("First budget"));
    assert!(!text.contains("Loan paid off"));

    Ok(())
}

#[laravel::test]
async fn the_report_suggests_the_three_nearest_medals_nearest_first(app: Application) -> laravel::Result<()> {
    let (mut user, summary) = reader_with_summary(&app).await?;
    let long_ago = date(2025, 9, 1);
    award(
        &mut user,
        &[
            "streaks.1",
            "savings_rate.1",
            "savings_rate.2",
            "net_worth.1",
            "net_worth.2",
            "net_worth.3",
            "net_worth.4",
            "monthly_saving.1",
            "monthly_saving.2",
        ],
        long_ago,
    )
    .await?;

    let props = report_props(&app, &user, &summary).await;
    let text = medals_text(&props);
    let at = |name: &str| text.find(&format!("{name}</strong>, "));

    assert_eq!(props["achievements"][0]["title"], "What you can unlock next");
    let (streak, rate, worth) = (
        at("Saving streak").unwrap(),
        at("Savings rate").unwrap(),
        at("Net worth").unwrap(),
    );
    assert!(streak < rate && rate < worth);
    assert!(at("Monthly saving").is_none());
    assert!(text.contains("<strong>1 month</strong> to go"));
    assert!(text.contains("89,776.95"));

    Ok(())
}

#[laravel::test]
async fn the_medals_block_is_dropped_when_there_is_nothing_to_say(app: Application) -> laravel::Result<()> {
    let (mut user, summary) = reader_with_summary(&app).await?;
    update!(user {
        longest_visit_streak: 400,
        longest_visit_week_streak: 60
    })
    .await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(category.id),
        transaction_date: date(2026, 2, 4),
    })
    .await?;

    let props = report_props(&app, &user, &summary).await;

    assert_eq!(props["achievements"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn the_report_hands_the_screen_both_halves_of_the_medals_block(app: Application) -> laravel::Result<()> {
    let (mut user, summary) = reader_with_summary(&app).await?;
    award(&mut user, &["streaks.1"], date(2026, 2, 1)).await?;

    let props = report_props(&app, &user, &summary).await;

    assert_eq!(props["achievements"].as_array().unwrap().len(), 2);
    assert_eq!(props["achievements"][0]["title"], "What you unlocked in February");
    assert_eq!(props["achievements"][0]["lines"].as_array().unwrap().len(), 1);
    assert_eq!(props["achievements"][1]["title"], "What you can unlock next");

    Ok(())
}
