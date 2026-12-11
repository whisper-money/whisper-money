//! The medal catalog, its ladders and the evaluator's rules, ported from the in-process tests of
//! `tests/Feature/Achievements/AchievementCatalogTest.php` and `AchievementEvaluatorTest.php`.

use std::collections::{BTreeMap, HashSet};

use app::models::User;
use app::services::achievements::catalog::{self, ALL, Ladder, TRACKS};
use app::services::achievements::evaluator::{self, Unlock, Unlocks};
use app::services::achievements::history::{History, Month};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

const LADDERS: [Ladder; 3] = [Ladder::Monthly, Ladder::Yearly, Ladder::NetWorth];

#[test]
fn the_catalog_holds_fifty_nine_medals_each_with_a_key_of_its_own() {
    let keys: HashSet<&str> = ALL.iter().map(|definition| definition.key).collect();

    assert_eq!(ALL.len(), 59);
    assert_eq!(keys.len(), 59);
}

#[test]
fn every_medal_sits_on_a_track_the_screen_draws() {
    let tracks: Vec<&str> = TRACKS.iter().map(|(track, _)| *track).collect();

    assert!(ALL.iter().all(|definition| tracks.contains(&definition.track)));
}

#[test]
fn the_medals_of_a_track_are_numbered_from_one_in_order() {
    for (track, _) in TRACKS {
        let tiers: Vec<u8> = catalog::of_track(track).map(|definition| definition.tier).collect();
        let expected: Vec<u8> = (1..=u8::try_from(tiers.len()).unwrap()).collect();

        assert_eq!(tiers, expected, "track {track}");
    }
}

#[test]
fn every_money_medal_has_a_rung_in_every_currency_shipped() {
    for definition in ALL.iter().filter(|definition| definition.ladder().is_some()) {
        for currency in catalog::ladder_currencies() {
            assert!(
                catalog::rung(definition.ladder().unwrap(), definition.tier, currency).is_some(),
                "{} in {currency}",
                definition.key
            );
        }
    }
}

#[test]
fn a_ladder_is_scaled_to_the_minor_units_of_its_currency() {
    assert_eq!(catalog::rung(Ladder::Monthly, 1, "EUR"), Some(10_000));
    assert_eq!(catalog::rung(Ladder::Monthly, 1, "COP"), Some(200_000));
    assert_eq!(catalog::rung(Ladder::Monthly, 1, "CLP"), Some(50_000));
}

#[test]
fn a_currency_without_a_ladder_is_measured_in_the_fallback() {
    assert_eq!(catalog::currency_for("JPY"), "USD");
    assert_eq!(catalog::currency_for("eur"), "EUR");
    assert_eq!(
        catalog::rung(Ladder::NetWorth, 1, "JPY"),
        catalog::rung(Ladder::NetWorth, 1, "USD")
    );
}

#[test]
fn the_ladders_ascend() {
    for currency in catalog::ladder_currencies() {
        for ladder in LADDERS {
            let rungs = catalog::rungs(ladder, currency);
            let mut sorted = rungs.clone();
            sorted.sort_unstable();
            sorted.dedup();

            assert_eq!(rungs, sorted, "{ladder:?} in {currency}");
        }
    }
}

/// A history of `months`, each counting one transaction with nothing left uncategorized unless
/// `shape` says otherwise.
fn history(months: &[(&str, Month)], shape: impl FnOnce(&mut History)) -> History {
    let months: BTreeMap<String, Month> = months
        .iter()
        .map(|(month, figures)| ((*month).to_owned(), *figures))
        .collect();
    let mut history = History {
        currency: "EUR".to_owned(),
        transactions: months.keys().map(|month| (month.clone(), 1)).collect(),
        uncategorized: months.keys().map(|month| (month.clone(), 0)).collect(),
        months,
        ..History::default()
    };
    shape(&mut history);
    history
}

fn savings(month: &str, savings: i64) -> (&str, Month) {
    (
        month,
        Month {
            savings,
            ..Month::default()
        },
    )
}

fn net(month: &str, net: i64) -> (&str, Month) {
    (
        month,
        Month {
            net,
            ..Month::default()
        },
    )
}

fn expense(month: &str, expense: i64) -> (&str, Month) {
    (
        month,
        Month {
            expense,
            ..Month::default()
        },
    )
}

async fn reader(longest_days: u16, longest_weeks: u16, last_active_at: Option<&str>) -> laravel::Result<User> {
    let last_active_at = last_active_at.map(|at| at.parse::<Timestamp>().unwrap());

    create!(User::factory() {
        currency_code: "EUR",
        longest_visit_streak: longest_days,
        longest_visit_week_streak: longest_weeks,
        last_active_at,
    })
    .await
}

fn evaluate(user: &User, history: &History) -> Unlocks {
    evaluator::read(user, history, "2026-09")
}

fn unlock<'a>(unlocks: &'a Unlocks, key: &str) -> Option<&'a Unlock> {
    unlocks.iter().find(|(found, _)| found == key).map(|(_, unlock)| unlock)
}

fn keys(unlocks: &Unlocks) -> Vec<&str> {
    unlocks.iter().map(|(key, _)| key.as_str()).collect()
}

#[laravel::test]
async fn evaluator_unlocks_the_visit_streaks_the_longest_run_passed_dated_to_the_last_visit(
    _app: Application,
) -> laravel::Result<()> {
    let user = reader(30, 0, Some("2026-09-20T08:00:00Z")).await?;
    let unlocks = evaluate(&user, &History::default());

    assert_eq!(keys(&unlocks), ["visits.1", "visits.2", "visits.3"]);
    let longest = unlock(&unlocks, "visits.3").unwrap();
    assert_eq!(longest.achieved_on(), "2026-09-20");
    assert_eq!(longest.value, Some(30));

    Ok(())
}

#[laravel::test]
async fn evaluator_unlocks_the_weekly_visit_streaks_off_their_own_run(_app: Application) -> laravel::Result<()> {
    let user = reader(1, 12, Some("2026-09-20T08:00:00Z")).await?;
    let unlocks = evaluate(&user, &History::default());

    assert_eq!(keys(&unlocks), ["visit_weeks.1", "visit_weeks.2"]);
    assert_eq!(unlock(&unlocks, "visit_weeks.2").unwrap().value, Some(12));

    Ok(())
}

#[laravel::test]
async fn evaluator_leaves_the_visit_streaks_alone_until_the_run_is_long_enough(
    _app: Application,
) -> laravel::Result<()> {
    let user = reader(2, 0, Some("2026-09-20T08:00:00Z")).await?;

    assert!(evaluate(&user, &History::default()).is_empty());

    Ok(())
}

#[laravel::test]
async fn evaluator_dates_a_milestone_to_the_month_it_was_crossed(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let history = history(
        &[
            savings("2023-01", 5000),
            savings("2023-02", 120_000),
            savings("2023-03", 300_000),
        ],
        |_| {},
    );
    let unlocks = evaluate(&user, &history);

    assert_eq!(unlock(&unlocks, "monthly_saving.1").unwrap().month, "2023-02");
    assert_eq!(unlock(&unlocks, "monthly_saving.2").unwrap().month, "2023-02");
    assert_eq!(unlock(&unlocks, "monthly_saving.3").unwrap().month, "2023-03");
    assert!(unlock(&unlocks, "monthly_saving.4").is_none());

    Ok(())
}

#[laravel::test]
async fn evaluator_freezes_the_figure_that_earned_the_medal(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let unlocks = evaluate(&user, &history(&[savings("2023-02", 276_000)], |_| {}));
    let medal = unlock(&unlocks, "monthly_saving.2").unwrap();

    assert_eq!(medal.value, Some(276_000));
    assert_eq!(medal.currency.as_deref(), Some("EUR"));

    Ok(())
}

#[laravel::test]
async fn evaluator_counts_a_yearly_ladder_per_calendar_year(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let history = history(
        &[
            savings("2023-11", 80_000),
            savings("2023-12", 80_000),
            savings("2024-01", 80_000),
        ],
        |_| {},
    );

    assert_eq!(
        unlock(&evaluate(&user, &history), "yearly_saving.1").unwrap().month,
        "2023-12"
    );

    Ok(())
}

#[laravel::test]
async fn evaluator_counts_a_streak_only_from_the_month_achievements_arrived(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let months: Vec<_> = ["2026-06", "2026-07", "2026-08", "2026-09", "2026-10", "2026-11"]
        .into_iter()
        .map(|month| net(month, 100))
        .collect();
    let unlocks = evaluator::read(&user, &history(&months, |_| {}), "2026-09");
    let streak = unlock(&unlocks, "streaks.1").unwrap();

    assert_eq!(streak.month, "2026-11");
    assert_eq!(streak.value, Some(3));

    Ok(())
}

#[laravel::test]
async fn evaluator_breaks_a_streak_on_a_month_in_the_red(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let months = [
        net("2026-01", 100),
        net("2026-02", 100),
        net("2026-03", -100),
        net("2026-04", 100),
        net("2026-05", 100),
    ];

    assert!(
        unlock(
            &evaluator::read(&user, &history(&months, |_| {}), "2026-01"),
            "streaks.1"
        )
        .is_none()
    );

    Ok(())
}

#[laravel::test]
async fn evaluator_counts_fully_categorized_months_in_a_row(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let months = [
        net("2024-01", 1),
        net("2024-02", 1),
        net("2024-03", 1),
        net("2024-04", 1),
    ];
    let history = history(&months, |history| {
        history.transactions = months.iter().map(|(month, _)| ((*month).to_owned(), 10)).collect();
        history.uncategorized.insert("2024-02".to_owned(), 3);
    });
    let unlocks = evaluate(&user, &history);

    assert_eq!(unlock(&unlocks, "categorized.1").unwrap().month, "2024-01");
    assert!(unlock(&unlocks, "categorized.2").is_none());

    Ok(())
}

#[laravel::test]
async fn evaluator_adds_transactions_up_and_dates_the_count_where_it_landed(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let history = history(&[net("2024-01", 1), net("2024-02", 1), net("2024-03", 1)], |history| {
        history.transactions = BTreeMap::from([
            ("2024-01".to_owned(), 20),
            ("2024-02".to_owned(), 25),
            ("2024-03".to_owned(), 10),
        ]);
    });
    let unlocks = evaluate(&user, &history);

    assert_eq!(unlock(&unlocks, "transactions.1").unwrap().month, "2024-01");
    assert_eq!(unlock(&unlocks, "transactions.2").unwrap().month, "2024-03");
    assert_eq!(unlock(&unlocks, "transactions.2").unwrap().value, Some(55));
    assert!(unlock(&unlocks, "transactions.3").is_none());

    Ok(())
}

#[laravel::test]
async fn evaluator_reads_an_emergency_fund_against_six_months_of_spending(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let names: Vec<String> = (1..=8).map(|month| format!("2024-{month:02}")).collect();
    let months: Vec<_> = names.iter().map(|month| expense(month, 100_000)).collect();
    let history = history(&months, |history| {
        history.liquid = names.iter().map(|month| (month.clone(), 0)).collect();
        history.liquid.insert("2024-07".to_owned(), 350_000);
    });
    let unlocks = evaluate(&user, &history);

    assert_eq!(unlock(&unlocks, "safety.2").unwrap().month, "2024-07");
    assert_eq!(unlock(&unlocks, "safety.2").unwrap().value, Some(350_000));
    assert!(unlock(&unlocks, "safety.3").is_none());

    Ok(())
}

#[laravel::test]
async fn evaluator_awards_nothing_on_half_a_window_of_history(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let months = [
        (
            "2024-01",
            Month {
                expense: 100_000,
                savings: 1,
                ..Month::default()
            },
        ),
        (
            "2024-02",
            Month {
                expense: 100_000,
                savings: 900_000,
                ..Month::default()
            },
        ),
    ];
    let history = history(&months, |history| {
        history.liquid = BTreeMap::from([("2024-01".to_owned(), 9_000_000), ("2024-02".to_owned(), 9_000_000)]);
    });
    let unlocks = evaluate(&user, &history);

    assert!(unlock(&unlocks, "safety.2").is_none());
    assert!(unlock(&unlocks, "momentum.1").is_none());

    Ok(())
}

#[laravel::test]
async fn evaluator_reads_a_year_of_net_worth_growth_as_a_percentage(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;
    let names: Vec<String> = (0..=12)
        .map(|index| format!("{}-{:02}", 2024 + (index + 11) / 12, (index + 11) % 12 + 1))
        .collect();
    let months: Vec<_> = names.iter().map(|month| net(month, 1)).collect();
    let history = history(&months, |history| {
        history.net_worth = names
            .iter()
            .enumerate()
            .map(|(index, month)| (month.clone(), if index == 12 { 1_150_000 } else { 1_000_000 }))
            .collect();
    });

    assert_eq!(
        unlock(&evaluate(&user, &history), "momentum.2").unwrap().percent,
        Some(15.0)
    );

    Ok(())
}

#[laravel::test]
async fn evaluator_finds_nothing_in_a_history_with_no_months(_app: Application) -> laravel::Result<()> {
    let user = reader(0, 0, None).await?;

    assert!(evaluate(&user, &History::default()).is_empty());

    Ok(())
}
