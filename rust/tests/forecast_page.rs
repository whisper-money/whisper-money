//! `GET /forecast` (`ForecastController@index`, `ShowForecastRequest`): behind its flag, the page
//! with its review prompt, the count deferred and the review only when asked for.

use app::enums::{AccountType, ForecastAlertLevel, ForecastFrequency};
use app::features;
use app::models::{Account, AccountBalance, ForecastAlert, ForecastItem, Transaction, User};
use app::services::forecast::{alerts, presenter};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::{Value, json};

fn with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

async fn forecast_user() -> laravel::Result<User> {
    let user = User::factory().onboarded().create().await?;
    user.features().activate(features::forecast).await?;
    create!(Account::factory() { user_id: user.id }).await?;

    Ok(user)
}

#[laravel::test]
async fn the_page_is_a_404_without_the_forecast_flag(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;

    app.get("/forecast").acting_as(&user).await.assert_not_found();

    Ok(())
}

/// Every forecast route of the PHP app, with rows of the user's in its path, so a `404` can only be
/// the flag's.
#[laravel::test]
async fn every_forecast_route_is_behind_the_flag_and_the_recurring_charges_ones_are_not(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let item = create!(ForecastItem::factory() { user_id: user.id, account_id: account.id }).await?;
    let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
    let alert = create!(ForecastAlert {
        user_id: user.id,
        account_id: account.id,
        month: date(2027, 1, 1),
        level: ForecastAlertLevel::Strong,
        first_seen_at: laravel::now().timestamp(),
    })
    .await?;
    let inventory: Value = serde_json::from_str(include_str!("../../parity/inventory.json"))?;
    let routes: Vec<(&str, String)> = inventory["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|entry| entry["id"].as_str()?.strip_prefix("route:")?.split_once(' '))
        .filter(|(_, path)| path.starts_with("/forecast"))
        // An unknown charge is a `404` of its own.
        .filter(|(_, path)| *path != "/forecast/recurring-charges/{key}")
        .map(|(method, path)| {
            let path = path
                .replace("{item}", &item.id.to_string())
                .replace("{account}", &account.id.to_string())
                .replace("{transaction}", &transaction.id.to_string())
                .replace("{alert}", &alert.id.to_string());
            (method, path)
        })
        .collect();
    assert!(routes.len() > 15, "{routes:?}");

    for flag in [false, true] {
        if flag {
            user.features().activate(features::forecast).await?;
        }
        for (method, path) in &routes {
            let request = match *method {
                "GET" => app.get(path),
                "POST" => app.post(path),
                "PUT" => app.put(path),
                "PATCH" => app.patch(path),
                // Asked for with the flag on, it would take the line from the routes after it.
                "DELETE" if flag => continue,
                _ => app.delete(path),
            };
            let status = request.acting_as(&user).await.status().as_u16();
            let hidden = !flag && !path.starts_with("/forecast/recurring-charges/");
            assert_eq!(status == 404, hidden, "{method} {path}, flag {flag}: {status}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn the_page_defers_the_count_and_leaves_the_review_out_until_asked(app: Application) -> laravel::Result<()> {
    let user = forecast_user().await?;

    app.get("/forecast?horizon=06")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("forecast/index")
        .equals("reviewPrompt", json!({ "hasLines": false, "reviewed": false }))
        .equals("forecast.horizon", 6)
        .equals("simulation", Value::Null)
        .missing("review")
        .deferred("default", &["newSuggestionCount"]);

    app.get("/forecast")
        .acting_as(&user)
        .header("x-inertia", "true")
        .header("x-inertia-partial-component", "forecast/index")
        .header("x-inertia-partial-data", "review,newSuggestionCount")
        .await
        .assert_ok()
        .assert_inertia()
        .equals("newSuggestionCount", 0)
        .equals("review.accountId", json!(null))
        .equals("review.annual", json!([]));

    Ok(())
}

#[laravel::test]
async fn someone_elses_account_is_a_404(app: Application) -> laravel::Result<()> {
    let user = forecast_user().await?;
    let stranger = User::factory().onboarded().create().await?;
    let theirs = create!(Account::factory() { user_id: stranger.id }).await?;

    app.get(format!("/forecast?account={}", theirs.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

/// The figures `get_forecast` answers from, for a user the tool itself turns away.
#[laravel::test(app = with_subscriptions)]
async fn never_forecasts_more_than_the_month_in_progress_and_the_next_one_without_pro(
    app: Application,
) -> laravel::Result<()> {
    app.travel_to("2026-11-26T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    create!(AccountBalance::factory() {
        account_id: account.id,
        balance_date: date(2026, 11, 20),
        balance: 100_000,
    })
    .await?;
    // Down to -500 in April 2027 alone, out of what is shown.
    for (name, amount, anchor, frequency) in [
        ("Salary", 300_000, date(2026, 1, 1), ForecastFrequency::Monthly),
        ("Rent", -190_000, date(2026, 1, 5), ForecastFrequency::Monthly),
        ("Car insurance", -700_000, date(2026, 4, 10), ForecastFrequency::Yearly),
    ] {
        create!(ForecastItem::factory().amount(amount) {
            user_id: user.id,
            account_id: account.id,
            space_id: account.space_id,
            name: name,
            frequency: frequency,
            anchor_date: anchor,
        })
        .await?;
    }

    let space_id = account.space_id.expect("a space");
    let overview = presenter::overview(&user, space_id, None, 12)
        .await?
        .expect("an overview");

    assert!(!overview.is_pro);
    let context = overview.context.expect("a forecast");
    let visible = context.visible_months(account.id);
    let shown: Vec<&str> = visible.iter().map(|month| month.month.as_str()).collect();
    assert_eq!(shown, ["2026-11", "2026-12"]);
    assert_eq!(context.alerts[&account.id].level, None);
    // No month shown has a problem, so none names a cause.
    let threshold = context.threshold(account.id);
    assert!(visible.iter().all(|month| alerts::level_of(month, threshold).is_none()));
    let locked = context.locked_months(account.id);
    assert_eq!(alerts::strong_count(locked, threshold), 1);
    let all = overview.all.expect("the total");
    assert_eq!(all["projection"][0]["month"], "2026-11");
    assert_eq!(all["projection"][1]["month"], "2026-12");
    assert_eq!(all["projection"].as_array().map(Vec::len), Some(2));
    assert_eq!(all["lockedAlertCount"], 1);

    Ok(())
}
