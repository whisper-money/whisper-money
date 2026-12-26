//! `App\Services\ExchangeRateService`, `AccountUserCurrencyService` and the two conversion
//! endpoints, ported from `tests/Feature/ExchangeRateServiceTest.php`,
//! `AccountUserCurrencyServiceTest.php`, `ExchangeRateEndpointTest.php` and
//! `ConvertedAmountsEndpointTest.php`.

use app::models::{ExchangeRate, User};
use app::services::account_user_currency::resolve_imported_currency;
use app::services::exchange_rates::ExchangeRates;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use serde_json::{Value, json};

async fn stored(base_currency: &str, day: Date, rates: Value) -> laravel::Result<ExchangeRate> {
    create!(ExchangeRate::factory() { base_currency, date: day, rates }).await
}

async fn stored_rates(base_currency: &str, day: Date) -> laravel::Result<Option<Value>> {
    Ok(ExchangeRate::query()
        .filter(ExchangeRate::base_currency.eq(base_currency) & ExchangeRate::date.eq(day))
        .first()
        .await?
        .map(|row| row.rates))
}

#[laravel::test]
async fn convert_returns_same_amount_when_source_equals_target(_app: Application) -> laravel::Result<()> {
    let http = client::fake();

    let amount = ExchangeRates::default()
        .convert("USD", "USD", 500_000, date(2026, 1, 15))
        .await?;

    assert_eq!(amount, 500_000);
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn convert_uses_cached_exchange_rates_from_database(_app: Application) -> laravel::Result<()> {
    let http = client::fake();
    stored("usd", date(2026, 1, 15), json!({ "eur": 0.85, "gbp": 0.72 })).await?;

    let amount = ExchangeRates::default()
        .convert("EUR", "USD", 500_000, date(2026, 1, 15))
        .await?;

    assert_eq!(amount, 588_235);
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn convert_fetches_from_api_on_cache_miss_and_stores_result(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/usd*",
        json!({ "usd": { "eur": 0.92, "gbp": 0.79 } }),
    );

    let amount = ExchangeRates::default()
        .convert("EUR", "USD", 300_000, date(2026, 2, 10))
        .await?;

    assert_eq!(amount, 326_087);
    assert_eq!(ExchangeRate::query().count().await?, 1);
    let row = ExchangeRate::query().first().await?.expect("the stored rates");
    assert_eq!((row.base_currency.as_str(), row.date), ("usd", date(2026, 2, 10)));
    assert_eq!(row.rates["eur"], json!(0.92));
    assert!(row.created_at.is_some() && row.updated_at.is_some());

    Ok(())
}

#[laravel::test]
async fn convert_uses_database_cache_on_second_call_for_same_currency_and_date(
    _app: Application,
) -> laravel::Result<()> {
    let http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/usd*",
        json!({ "usd": { "eur": 0.90, "gbp": 0.75 } }),
    );

    ExchangeRates::default()
        .convert("EUR", "USD", 100_000, date(2026, 1, 20))
        .await?;
    http.assert_sent_count(1);
    laravel::cache::flush().await?;
    ExchangeRates::default()
        .convert("GBP", "USD", 200_000, date(2026, 1, 20))
        .await?;

    http.assert_sent_count(1);

    Ok(())
}

/// PHP counts the `select`s; the same lifetime shows here as rates still read once the row is gone.
#[laravel::test]
async fn convert_memoizes_exchange_rates_during_service_lifetime(_app: Application) -> laravel::Result<()> {
    let http = client::fake();
    let row = stored("usd", date(2026, 1, 15), json!({ "eur": 0.85, "gbp": 0.72 })).await?;
    let mut rates = ExchangeRates::default();

    rates.convert("EUR", "USD", 100_000, date(2026, 1, 15)).await?;
    row.delete().await?;

    assert_eq!(rates.convert("GBP", "USD", 200_000, date(2026, 1, 15)).await?, 277_778);
    assert_eq!(rates.rates("USD", date(2026, 1, 15)).await?.len(), 2);
    http.assert_nothing_sent();

    Ok(())
}

/// PHP counts the `select`s; here, rows stored after the preload missed them are never read.
#[laravel::test]
async fn preloaded_missing_rates_do_not_trigger_per_date_database_lookups(_app: Application) -> laravel::Result<()> {
    let http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/usd*",
        json!({ "usd": { "eur": 0.90, "gbp": 0.75 } }),
    );
    let mut rates = ExchangeRates::default();

    rates.preload("USD", &[date(2026, 2, 10), date(2026, 2, 11)]).await?;
    stored("usd", date(2026, 2, 10), json!({ "eur": 0.5 })).await?;

    assert_eq!(rates.convert("EUR", "USD", 100_000, date(2026, 2, 10)).await?, 111_111);
    rates.convert("GBP", "USD", 200_000, date(2026, 2, 11)).await?;
    http.assert_sent_count(2);

    Ok(())
}

#[laravel::test]
async fn convert_returns_unconverted_amount_when_rate_is_missing(_app: Application) -> laravel::Result<()> {
    stored("usd", date(2026, 1, 15), json!({ "eur": 0.85 })).await?;

    let amount = ExchangeRates::default()
        .convert("XYZ", "USD", 100_000, date(2026, 1, 15))
        .await?;

    assert_eq!(amount, 100_000);

    Ok(())
}

#[laravel::test]
async fn convert_is_case_insensitive_for_currency_codes(_app: Application) -> laravel::Result<()> {
    stored("usd", date(2026, 1, 15), json!({ "eur": 0.85 })).await?;
    let mut rates = ExchangeRates::default();

    let upper = rates.convert("EUR", "USD", 100_000, date(2026, 1, 15)).await?;
    let lower = rates.convert("eur", "usd", 100_000, date(2026, 1, 15)).await?;

    assert_eq!(upper, lower);

    Ok(())
}

#[laravel::test]
async fn get_rates_returns_cached_rates_from_database(_app: Application) -> laravel::Result<()> {
    stored("eur", date(2026, 1, 15), json!({ "usd": 1.10, "gbp": 0.84 })).await?;
    let http = client::fake();

    let mut service = ExchangeRates::default();
    let rates = service.rates("EUR", date(2026, 1, 15)).await?;

    assert_eq!(rates["usd"], json!(1.10));
    assert!(rates.contains_key("gbp"));
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn get_rates_fetches_and_stores_when_not_cached(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with(
        "cdn.jsdelivr.net/*currencies/eur*",
        json!({ "eur": { "usd": 1.08, "jpy": 158.5 } }),
    );

    let mut service = ExchangeRates::default();
    let rates = service.rates("eur", date(2026, 1, 10)).await?;

    assert_eq!(rates["usd"], json!(1.08));
    assert_eq!(
        stored_rates("eur", date(2026, 1, 10))
            .await?
            .map(|rates| rates["usd"].clone()),
        Some(json!(1.08))
    );

    Ok(())
}

#[laravel::test]
async fn get_rates_tolerates_another_request_storing_rates_after_preload_miss(
    _app: Application,
) -> laravel::Result<()> {
    let _http = client::fake().with("cdn.jsdelivr.net/*currencies/eur*", json!({ "eur": { "usd": 1.08 } }));
    let mut service = ExchangeRates::default();

    service.preload("eur", &[date(2026, 3, 27)]).await?;
    stored("eur", date(2026, 3, 27), json!({ "usd": 1.07 })).await?;

    assert_eq!(service.rates("eur", date(2026, 3, 27)).await?["usd"], json!(1.08));
    assert_eq!(
        stored_rates("eur", date(2026, 3, 27)).await?,
        Some(json!({ "usd": 1.08 }))
    );
    assert_eq!(ExchangeRate::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn get_rates_caps_future_dates_to_today(_app: Application) -> laravel::Result<()> {
    stored("eur", laravel::now().date(), json!({ "usd": 1.12 })).await?;
    let http = client::fake();

    let mut service = ExchangeRates::default();
    let rates = service.rates("EUR", date(2099, 6, 15)).await?;

    assert_eq!(rates["usd"], json!(1.12));
    http.assert_nothing_sent();

    Ok(())
}

#[laravel::test]
async fn convert_rescales_between_currencies_with_different_decimals(_app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    stored(
        "eur",
        date(2026, 1, 15),
        json!({ "cop": 4300.0, "kwd": 0.32, "btc": 0.000_01 }),
    )
    .await?;
    let mut rates = ExchangeRates::default();
    let day = date(2026, 1, 15);

    assert_eq!(rates.convert("COP", "EUR", 100_000, day).await?, 2326);
    assert_eq!(rates.convert("BTC", "EUR", 50_000_000, day).await?, 5_000_000);
    assert_eq!(rates.convert("KWD", "EUR", 32000, day).await?, 10000);

    Ok(())
}

#[laravel::test]
async fn convert_falls_back_to_the_target_scale_when_no_rate_is_found(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("*", client::response().status(404).json(json!([])));

    let amount = ExchangeRates::default()
        .convert("COP", "EUR", 100_000, date(2026, 1, 15))
        .await?;

    assert_eq!(amount, 10_000_000);

    Ok(())
}

#[laravel::test]
async fn imported_currency_keeps_a_valid_reported_currency_uppercased(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { currency_code: "USD" }).await?;

    assert_eq!(resolve_imported_currency(Some("GBP"), &user).await?, "GBP");
    assert_eq!(resolve_imported_currency(Some("gbp"), &user).await?, "GBP");

    Ok(())
}

#[laravel::test]
async fn imported_currency_falls_back_to_the_user_currency_for_xxx_empty_or_missing_codes(
    _app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() { currency_code: "USD" }).await?;

    for reported in [Some("XXX"), Some("xxx"), Some(""), None] {
        assert_eq!(resolve_imported_currency(reported, &user).await?, "USD", "{reported:?}");
    }

    Ok(())
}

#[laravel::test]
async fn imported_currency_falls_back_to_the_app_default_when_the_bank_and_the_user_lack_one(
    _app: Application,
) -> laravel::Result<()> {
    let user = create!(User::factory() { currency_code: "XXX" }).await?;

    assert_eq!(resolve_imported_currency(Some("XXX"), &user).await?, "EUR");

    Ok(())
}

#[laravel::test]
async fn the_exchange_rate_endpoint_converts_an_amount_at_a_date(app: Application) -> laravel::Result<()> {
    let _http = client::fake().prevent_stray_requests();
    let user = User::factory().onboarded().create().await?;
    stored("eur", date(2025, 11, 11), json!({ "eur": 1.0, "usd": 2.0 })).await?;
    let url =
        |from: &str, to: &str, date: &str| format!("/api/exchange-rate?from={from}&to={to}&date={date}&amount=12000");

    app.get(url("USD", "EUR", "2025-11-11"))
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_exact_json(json!({ "amount": 6000 }));
    app.get(url("GBP", "EUR", "2025-11-11"))
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_exact_json(json!({ "amount": null }));
    app.get(url("EUR", "EUR", "2025-11-11"))
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_ok()
        .assert_exact_json(json!({ "amount": 12000 }));
    app.get(url("USD", "EUR", "11/11/2025"))
        .acting_as(&user)
        .header("accept", "application/json")
        .await
        .assert_unprocessable()
        .assert_json_path("errors.date.0", "The date field must match the format Y-m-d.");
    app.get(url("USD", "EUR", "2025-11-11"))
        .header("accept", "application/json")
        .await
        .assert_unauthorized();

    Ok(())
}

#[laravel::test]
async fn the_converted_amounts_endpoint_converts_each_amount_at_its_own_date(app: Application) -> laravel::Result<()> {
    let _http = client::fake().prevent_stray_requests();
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    stored("eur", date(2025, 11, 11), json!({ "eur": 1.0, "usd": 2.0 })).await?;
    stored("eur", date(2025, 11, 12), json!({ "eur": 1.0, "usd": 4.0, "gbp": 0.5 })).await?;

    app.post("/api/converted-amounts")
        .acting_as(&user)
        .json(json!({ "items": [
            { "from": "USD", "amount": 12000, "date": "2025-11-11" },
            { "from": "USD", "amount": "12000", "date": "2025-11-12" },
            { "from": "GBP", "amount": -1000, "date": "2025-11-12" },
            { "from": "GBP", "amount": 1000, "date": "2025-11-11" },
            { "from": "EUR", "amount": 5, "date": "2025-11-11" },
            { "from": "USD", "amount": 1, "date": "2022-10-19" },
        ] }))
        .await
        .assert_ok()
        .assert_exact_json(json!({ "amounts": [6000, 3000, -2000, null, 5, null] }));

    Ok(())
}

#[laravel::test]
async fn the_converted_amounts_endpoint_rejects_malformed_items(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let post = |body: Value| app.post("/api/converted-amounts").acting_as(&user).json(body);

    post(json!({ "items": [
        { "from": "DOLLARS", "amount": "ten", "date": "11/11/2025" },
        { "from": "USD", "amount": 1.5 },
    ] }))
    .await
    .assert_unprocessable()
    .assert_exact_json(json!({
        "message": "The items.0.from field must be 3 characters. (and 4 more errors)",
        "errors": {
            "items.0.from": ["The items.0.from field must be 3 characters."],
            "items.0.amount": ["The items.0.amount field must be an integer."],
            "items.1.amount": ["The items.1.amount field must be an integer."],
            "items.0.date": ["The items.0.date field must match the format Y-m-d."],
            "items.1.date": ["The items.1.date field is required."],
        },
    }));
    post(json!({ "items": vec![json!({ "from": "USD", "amount": 1, "date": "2025-11-11" }); 501] }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.items.0", "The items field must not have more than 500 items.");
    post(json!({ "items": [] }))
        .await
        .assert_unprocessable()
        .assert_json_path("errors.items.0", "The items field is required.");
    app.post("/api/converted-amounts")
        .json(json!({ "items": [] }))
        .await
        .assert_unauthorized();

    Ok(())
}

/// Random amounts between currencies of 0, 2, 3 and 8 decimals, some rates missing or 0, as PHP's
/// own arithmetic converts them (`App\Support\Money`, generated by a PHP script into the fixture).
#[laravel::test]
async fn conversions_match_the_ones_php_computes(_app: Application) -> laravel::Result<()> {
    let _http = client::fake().prevent_stray_requests();
    let fixture: Value = serde_json::from_str(include_str!("fixtures/conversions-by-php.json"))?;
    let day = date(2026, 1, 15);
    for (base, rates) in fixture["rates"].as_object().expect("rates by base") {
        stored(base, day, rates.clone()).await?;
    }
    let mut rates = ExchangeRates::default();

    for case in fixture["cases"].as_array().expect("cases") {
        let (from, to) = (
            case["from"].as_str().unwrap_or_default(),
            case["to"].as_str().unwrap_or_default(),
        );
        let amount = case["amount"].as_i64().unwrap_or_default();

        let converted = rates.convert_or_null(from, to, amount, day).await?;

        assert_eq!(converted, case["expected"].as_i64(), "{case}");
    }

    Ok(())
}

#[laravel::test]
async fn the_converted_amounts_endpoint_takes_the_items_as_form_fields_too(app: Application) -> laravel::Result<()> {
    let _http = client::fake().prevent_stray_requests();
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    stored("eur", date(2025, 11, 11), json!({ "usd": 2.0 })).await?;

    app.post("/api/converted-amounts")
        .acting_as(&user)
        .header("accept", "application/json")
        .form([
            ("items[0][from]", "USD"),
            ("items[0][amount]", "12000"),
            ("items[0][date]", "2025-11-11"),
        ])
        .await
        .assert_ok()
        .assert_exact_json(json!({ "amounts": [6000] }));

    Ok(())
}
