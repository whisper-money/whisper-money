//! `App\Services\CurrencyConversionService`, ported from `tests/Feature/CurrencyConversionServiceTest.php`.

use crate::support::fail_queries;
use crate::support::logs::Logs;
use app::services::currency_api::CurrencyApi;
use laravel::cache;
use laravel::http::client;
use laravel::testing::prelude::*;
use serde_json::json;
use tracing::Level;

#[laravel::test]
async fn converts_using_cdn_rates(_app: Application) -> laravel::Result<()> {
    let _http = client::fake()
        .with(
            "cdn.jsdelivr.net/*currencies/eur*",
            json!({ "eur": { "btc": 0.000_015, "eth": 0.0004 } }),
        )
        .with("cdn.jsdelivr.net/*currencies/usd*", json!({ "usd": { "ars": 1400.0 } }));
    let mut api = CurrencyApi::default();

    assert_eq!(api.convert("BTC", "EUR", 2.0, "2026-01-15").await?, 2.0 / 0.000_015);
    assert_eq!(api.convert("ARS", "USD", 2800.0, "2026-01-15").await?, 2.0);

    Ok(())
}

#[laravel::test]
async fn returns_quantity_when_source_equals_target(_app: Application) -> laravel::Result<()> {
    let http = client::fake();

    assert_eq!(
        CurrencyApi::default()
            .convert("EUR", "EUR", 150.0, "2026-01-15")
            .await?,
        150.0
    );
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn returns_zero_when_source_currency_not_found(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/eur*",
        json!({ "eur": { "btc": 0.000_015 } }),
    );

    assert_eq!(
        CurrencyApi::default()
            .convert("UNKNOWN", "EUR", 10.0, "2026-01-15")
            .await?,
        0.0
    );

    Ok(())
}

#[laravel::test]
async fn uses_fallback_url_when_primary_fails(_app: Application) -> laravel::Result<()> {
    let _http = client::fake()
        .with(
            "cdn.jsdelivr.net/*",
            client::response().status(500).body("Server Error"),
        )
        .with(
            "currency-api.pages.dev/*currencies/eur*",
            json!({ "eur": { "btc": 0.000_02 } }),
        );

    assert_eq!(
        CurrencyApi::default().convert("BTC", "EUR", 1.0, "2026-01-15").await?,
        1.0 / 0.000_02
    );

    Ok(())
}

#[laravel::test]
async fn degrades_to_zero_when_both_primary_and_fallback_fail(_app: Application) -> laravel::Result<()> {
    for (status, to) in [(500, "EUR"), (404, "XXX")] {
        cache::flush().await?;
        let _http = client::fake().with("*", client::response().status(status).body("Error"));

        assert_eq!(CurrencyApi::default().convert("BTC", to, 1.0, "2026-01-15").await?, 0.0);
    }

    Ok(())
}

#[laravel::test]
async fn degrades_to_zero_and_stops_walking_dates_when_the_source_times_out(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with("*", client::failed_connection());

    assert_eq!(
        CurrencyApi::default().convert("BTC", "EUR", 1.0, "2026-01-15").await?,
        0.0
    );
    // The first candidate date only, primary and fallback: not every day of the lookback.
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test]
async fn caches_rates_across_service_instances_so_repeat_lookups_skip_http(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/eur*",
        json!({ "eur": { "btc": 0.000_015 } }),
    );

    CurrencyApi::default().convert("BTC", "EUR", 1.0, "2026-01-15").await?;
    CurrencyApi::default().convert("BTC", "EUR", 1.0, "2026-01-15").await?;

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn falls_back_to_previous_historical_date_when_requested_release_is_missing(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake()
        .with("cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@2025-12-10/*", 404)
        .with("currency-api.pages.dev/v1/2025-12-10/*", 404)
        .with(
            "cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@2025-12-09/*",
            json!({ "usd": { "eur": 0.9 } }),
        );

    assert_eq!(
        CurrencyApi::default().convert("EUR", "USD", 90.0, "2025-12-10").await?,
        100.0
    );
    http.assert_sent_count(3);

    Ok(())
}

#[laravel::test]
async fn caches_rates_so_same_currency_and_date_makes_only_one_http_request(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/eur*",
        json!({ "eur": { "btc": 0.000_015, "eth": 0.0004 } }),
    );
    let mut api = CurrencyApi::default();

    api.convert("BTC", "EUR", 1.0, "2026-01-15").await?;
    api.convert("ETH", "EUR", 5.0, "2026-01-15").await?;

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn different_dates_make_separate_requests(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/eur*",
        json!({ "eur": { "btc": 0.000_015 } }),
    );
    let mut api = CurrencyApi::default();

    api.convert("BTC", "EUR", 1.0, "2026-01-15").await?;
    api.convert("BTC", "EUR", 1.0, "2026-01-16").await?;

    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test]
async fn answers_a_date_before_the_first_release_without_any_request(_app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let mut api = CurrencyApi::default();

    assert!(api.rates_for("EUR", "2022-10-19").await?.is_empty());
    assert_eq!(api.convert("BTC", "EUR", 1.0, "2024-03-01").await?, 0.0);
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn drops_lookback_dates_before_the_first_release(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with("*", 404);

    CurrencyApi::default().rates_for("EUR", "2024-03-03").await?;

    // 2024-03-03 and 2024-03-02, primary and fallback each; nothing earlier.
    http.assert_sent_count(4);

    Ok(())
}

#[laravel::test]
async fn caches_a_historical_date_every_source_404s_for_as_long_as_a_real_release(
    app: Application,
) -> laravel::Result<()> {
    let _http = client::fake().with("*", 404);

    CurrencyApi::default().rates_for("EUR", "2025-06-10").await?;
    app.travel(29.days());

    assert_eq!(
        cache::get::<serde_json::Value>("currency-rates:eur:2025-06-10").await?,
        Some(json!({}))
    );

    Ok(())
}

#[laravel::test]
async fn caches_an_empty_result_briefly_when_it_may_not_be_permanent(app: Application) -> laravel::Result<()> {
    let recent = (laravel::now().date() - 2.days()).to_string();

    for (date, answer) in [
        (recent.as_str(), client::response().status(404)),
        ("2025-06-10", client::response().status(500)),
    ]
    .map(|(date, answer)| (date, Some(answer)))
    .into_iter()
    .chain([("2025-06-10", None)])
    {
        cache::flush().await?;
        app.travel_back();
        let _http = match answer {
            Some(answer) => client::fake().with("*", answer),
            None => client::fake().with("*", client::failed_connection()),
        };

        CurrencyApi::default().rates_for("EUR", date).await?;
        app.travel(11.minutes());

        assert!(!cache::has(&format!("currency-rates:eur:{date}")).await?, "{date}");
    }

    Ok(())
}

#[laravel::test]
async fn still_looks_up_the_first_release_day_itself(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@2024-03-02/*",
        json!({ "eur": { "usd": 1.08 } }),
    );

    let rates = CurrencyApi::default().rates_for("EUR", "2024-03-02").await?.clone();

    assert_eq!(serde_json::Value::Object(rates), json!({ "usd": 1.08 }));
    http.assert_sent_count(1);

    Ok(())
}

/// A divergence from PHP, which would request these too and get 404s back.
#[laravel::test]
async fn answers_a_code_that_is_not_three_letters_without_any_request(_app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let mut api = CurrencyApi::default();

    for code in ["../", "e r", "€ab", "eu"] {
        assert!(api.rates_for(code, "2026-01-15").await?.is_empty(), "{code}");
    }
    http.assert_nothing_sent();

    Ok(())
}

/// The `database` store, whose queries [`fail_queries`] can break.
fn cached_in_the_database() -> Application {
    app::testing::configure().with_env("CACHE_STORE", "database").create()
}

fn deadlock_on_cache_writes() {
    fail_queries(|sql| sql.starts_with("insert") && sql.contains("`cache`"));
}

#[laravel::test(app = cached_in_the_database)]
async fn returns_the_fetched_rates_when_the_cache_write_deadlocks(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/eur*",
        json!({ "eur": { "btc": 0.000_015 } }),
    );
    deadlock_on_cache_writes();
    let logs = Logs::capture();

    let rates = CurrencyApi::default().rates_for("EUR", "2026-01-15").await?.clone();

    assert_eq!(serde_json::Value::Object(rates), json!({ "btc": 0.000_015 }));
    let warnings = logs.at(Level::WARN);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].field("message"), Some("Currency rate cache write failed"));
    assert_eq!(warnings[0].field("key"), Some("currency-rates:eur:2026-01-15"));

    Ok(())
}

#[laravel::test(app = cached_in_the_database)]
async fn memoizes_rates_in_request_when_the_cache_write_deadlocks(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/eur*",
        json!({ "eur": { "btc": 0.000_015 } }),
    );
    deadlock_on_cache_writes();
    let mut api = CurrencyApi::default();

    api.rates_for("EUR", "2026-01-15").await?;
    api.rates_for("EUR", "2026-01-15").await?;

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = cached_in_the_database)]
async fn the_cache_write_guard_does_not_swallow_a_broken_cache_read(_app: Application) {
    let http = client::fake();
    fail_queries(|sql| sql.starts_with("select") && sql.contains("`cache`"));

    assert!(CurrencyApi::default().rates_for("EUR", "2026-01-15").await.is_err());
    http.assert_nothing_sent();
}
