//! The "Recurring charges" panel's routes: one charge's
//! last months, its kind and the charges seen.

use app::enums::{
    AccountType, ForecastAlertLevel, RecurringChargeKind, RecurringChargeKindSource, RecurringLinkSource,
    RecurringLinkStatus,
};
use app::models::{
    Account, ForecastAlert, ForecastItem, ForecastRecurringKind, ForecastRecurringLink, ForecastRecurringView,
    Transaction, User,
};
use app::services::forecast::recurring;
use app::services::wayfinder::routes::known_to_the_frontend;
use app::support::cache_store::SerializedValues;
use laravel::http::Method;
use laravel::model::create;
use laravel::testing::TestRequest;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;
use serde_json::json;

/// A user with the panel and a streaming subscription charged on the 5th of the last 4 months.
async fn subscriber(app: &Application) -> laravel::Result<(User, String)> {
    app.travel_to("2026-11-26T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let user = User::find(user.id).await?.expect("the user");
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    for day in ["2026-08-05", "2026-09-05", "2026-10-05", "2026-11-05"] {
        create!(Transaction::factory() {
            user_id: user.id,
            space_id: user.current_space_id,
            account_id: account.id,
            category_id: None::<laravel::str::Uuid>,
            description: "NETFLIX.COM",
            transaction_date: day.parse::<laravel::time::civil::Date>()?,
            amount: -1299_i64,
            currency_code: "EUR",
        })
        .await?;
    }
    let space_id = user.current_space_id.expect("a space");
    let charges = recurring::for_user(user.id, space_id, user.local_today()).await?;
    assert_eq!(charges.len(), 1);
    let key = charges[0].key.clone();

    Ok((user, key))
}

#[laravel::test]
async fn a_charge_shows_its_last_twelve_months(app: Application) -> laravel::Result<()> {
    let (user, key) = subscriber(&app).await?;

    app.get(format!("/forecast/recurring-charges/{key}"))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("lastCharge", 1299)
        .assert_json_path("total", 5196)
        .assert_json_path("average", 1299)
        .assert_json_path("months.11.month", "2026-11");
    app.get(format!("/forecast/recurring-charges/{}", "0".repeat(40)))
        .acting_as(&user)
        .await
        .assert_not_found();
    app.get(format!("/forecast/recurring-charges/{}", key.to_uppercase()))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

/// Every forecast route the frontend knows (`resources/wayfinder/routes.txt`), with rows of the user's in its path, so a `404` can only be
/// the flag's.
#[laravel::test]
async fn every_forecast_route_is_behind_the_flag_and_the_recurring_charges_ones_only_need_a_login(
    app: Application,
) -> laravel::Result<()> {
    let (user, key) = subscriber(&app).await?;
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
    let link = create!(ForecastRecurringLink {
        user_id: user.id,
        account_id: account.id,
        charge_key: key.clone(),
        charge_fingerprint: "netflix",
        charge_name: "NETFLIX",
        concept_key: "0".repeat(40),
        fingerprint: "netflix video",
        name: "NETFLIX VIDEO",
        status: RecurringLinkStatus::Linked,
        source: RecurringLinkSource::Auto,
    })
    .await?;
    // By method, then path: a later request may undo what an earlier one needs (`start-over`).
    let mut signatures: Vec<(String, String)> = known_to_the_frontend(app.routes())?
        .into_iter()
        .filter(|route| route.uri.starts_with("/forecast"))
        .map(|route| {
            let method = route.methods.iter().find(|method| *method != "head").expect("a method");
            (method.to_uppercase(), route.uri)
        })
        .collect();
    signatures.sort();
    let routes: Vec<(Method, String)> = signatures
        .into_iter()
        .map(|(method, uri)| {
            let path = uri
                .replace("{key}", &key)
                .replace("{item}", &item.id.to_string())
                .replace("{account}", &account.id.to_string())
                .replace("{transaction}", &transaction.id.to_string())
                .replace("{alert}", &alert.id.to_string())
                .replace("{link}", &link.id.to_string());
            (method.parse().expect("a method"), path)
        })
        .collect();
    assert!(routes.len() > 15, "{routes:?}");

    for (method, path) in &routes {
        app.request(method.clone(), path)
            .await
            .assert_redirect_to("http://localhost/register");
    }
    for flag in [false, true] {
        if flag {
            user.features().activate(app::features::forecast).await?;
        }
        for (method, path) in &routes {
            // With the flag on it would take the line from the routes after it.
            if flag && *method == Method::DELETE {
                continue;
            }
            let response = app.request(method.clone(), path).acting_as(&user).await;
            let status = response.status().as_u16();
            let hidden = !flag && !path.starts_with("/forecast/recurring-charges/");
            assert_eq!(status == 404, hidden, "{method} {path}, flag {flag}: {status}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn the_user_sets_a_charges_kind_over_the_ais(app: Application) -> laravel::Result<()> {
    let (user, key) = subscriber(&app).await?;
    create!(ForecastRecurringKind {
        user_id: user.id,
        space_id: user.current_space_id,
        charge_key: key.clone(),
        kind: Some(RecurringChargeKind::Subscription),
        source: RecurringChargeKindSource::Ai,
    })
    .await?;

    app.put("/forecast/recurring-charges/kinds")
        .acting_as(&user)
        .header("referer", "/transactions")
        .json(json!({ "key": key, "kind": "fixed" }))
        .await
        .assert_redirect_to("/transactions");

    let kinds = ForecastRecurringKind::query()
        .filter(ForecastRecurringKind::user_id.eq(user.id))
        .get()
        .await?;
    assert_eq!(kinds.len(), 1);
    assert_eq!(kinds[0].kind, Some(RecurringChargeKind::Fixed));
    assert_eq!(kinds[0].source, RecurringChargeKindSource::User);

    app.put("/forecast/recurring-charges/kinds")
        .acting_as(&user)
        .json(json!({ "key": "short", "kind": "rent" }))
        .await
        .assert_invalid(&["key", "kind"]);
    app.put("/forecast/recurring-charges/kinds")
        .acting_as(&user)
        .json(json!({ "key": key }))
        .await
        .assert_invalid(&["kind"]);
    app.put("/forecast/recurring-charges/kinds")
        .acting_as(&user)
        .json(json!({ "key": "a".repeat(40), "kind": "fixed" }))
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_dismissed_charge_leaves_the_list_until_it_is_restored(app: Application) -> laravel::Result<()> {
    let (user, key) = subscriber(&app).await?;

    for (kind, charges, dismissed) in [(json!("not_recurring"), 0, 1), (json!(null), 1, 0)] {
        app.put("/forecast/recurring-charges/kinds")
            .acting_as(&user)
            .json(json!({ "key": key, "kind": kind }))
            .await
            .assert_redirect();
        let panel = recurring::present(&user, user.current_space_id.expect("a space")).await?;

        assert_eq!(panel["charges"].as_array().map(Vec::len), Some(charges));
        assert_eq!(panel["totals"].as_array().map(Vec::len), Some(charges));
        assert_eq!(panel["dismissed"].as_array().map(Vec::len), Some(dismissed));
    }

    Ok(())
}

#[laravel::test]
async fn seen_charges_keep_the_first_time(app: Application) -> laravel::Result<()> {
    let (user, key) = subscriber(&app).await?;

    app.post("/forecast/recurring-charges/views")
        .acting_as(&user)
        .json(json!({ "keys": [key] }))
        .await
        .assert_redirect();
    let first = ForecastRecurringView::query()
        .filter(ForecastRecurringView::user_id.eq(user.id))
        .get()
        .await?;
    assert_eq!(first.len(), 1);

    app.travel_to("2026-11-27T12:00:00Z".parse::<Timestamp>()?);
    app.post("/forecast/recurring-charges/views")
        .acting_as(&user)
        .json(json!({ "keys": [key] }))
        .await
        .assert_redirect();
    let again = ForecastRecurringView::query()
        .filter(ForecastRecurringView::user_id.eq(user.id))
        .get()
        .await?;
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].seen_at, first[0].seen_at);

    app.post("/forecast/recurring-charges/views")
        .acting_as(&user)
        .json(json!({ "keys": [key.clone(), key] }))
        .await
        .assert_invalid(&["keys.0", "keys.1"]);
    app.post("/forecast/recurring-charges/views")
        .acting_as(&user)
        .json(json!({ "keys": ["x"] }))
        .await
        .assert_invalid(&["keys.0"]);

    Ok(())
}

#[laravel::test]
async fn the_transactions_page_defers_the_panel_once(app: Application) -> laravel::Result<()> {
    let (user, key) = subscriber(&app).await?;

    app.get("/transactions")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .deferred("recurring-charges", &["recurringCharges"]);
    app.get("/transactions")
        .acting_as(&user)
        .header("x-inertia", "true")
        .header("x-inertia-partial-component", "transactions/index")
        .header("x-inertia-partial-data", "recurringCharges")
        .await
        .assert_ok()
        .assert_inertia()
        .equals("recurringCharges.charges.0.key", key)
        .equals("recurringCharges.charges.0.isNew", true)
        .equals("recurringCharges.unreviewedCount", 1)
        .equals("recurringCharges.dismissed", json!([]))
        .equals(
            "recurringCharges.totals",
            json!([{ "currencyCode": "EUR", "monthly": 1299, "yearly": 15588 }]),
        );

    Ok(())
}

/// The routes keep `{key}` to charge keys: another method on a route's path is a `405`, and a path
/// no route takes a `404`, for guests too, before any middleware.
#[laravel::test]
async fn other_methods_are_refused(app: Application) -> laravel::Result<()> {
    let (user, key) = subscriber(&app).await?;

    for (method, path, status) in [
        (Method::GET, "/forecast/recurring-charges/kinds".to_owned(), 405),
        (Method::POST, "/forecast/recurring-charges/kinds".to_owned(), 405),
        (Method::GET, "/forecast/recurring-charges/views".to_owned(), 405),
        (Method::DELETE, "/forecast/recurring-charges/views".to_owned(), 405),
        (Method::GET, "/forecast/recurring-charges/links".to_owned(), 405),
        (Method::GET, "/forecast/recurring-charges/rejections".to_owned(), 405),
        (Method::PUT, format!("/forecast/recurring-charges/{key}"), 405),
        (Method::POST, "/forecast/recurring-charges/drops".to_owned(), 404),
    ] {
        let response = app.request(method.clone(), &path).acting_as(&user).await;
        assert_eq!(response.status().as_u16(), status, "{method} {path} as the user");
        let response = app.request(method.clone(), &path).await;
        assert_eq!(response.status().as_u16(), status, "{method} {path} as a guest");
    }

    Ok(())
}

/// Whether the user's recurring charges are still kept once `request` is answered.
async fn still_kept_after(user: &User, request: TestRequest) -> laravel::Result<bool> {
    let space_id = user.current_space_id.expect("a space");
    recurring::kept(user, space_id).await?;

    let status = request.acting_as(user).await.status().as_u16();
    assert!((200..400).contains(&status), "answered {status}");

    let key = format!("forecast:recurring-charges:v4:{}:{space_id}", user.id);
    Ok(SerializedValues::database()?.array(&key).await?.is_some())
}

#[laravel::test]
async fn a_row_a_file_import_posts_forgets_the_kept_charges_and_one_added_by_hand_does_not(
    app: Application,
) -> laravel::Result<()> {
    let (user, _) = subscriber(&app).await?;
    let account = Account::query()
        .filter(Account::user_id.eq(user.id))
        .first()
        .await?
        .expect("the account");

    for (source, kept) in [("imported", false), ("manually_created", true)] {
        let request = app.post("/transactions").json(json!({
            "account_id": account.id,
            "description": "Coffee",
            "transaction_date": "2026-11-25",
            "amount": -350,
            "currency_code": "EUR",
            "source": source,
        }));

        assert_eq!(still_kept_after(&user, request).await?, kept, "{source}");
    }

    Ok(())
}

#[laravel::test]
async fn covering_an_account_or_leaving_it_out_forgets_the_kept_charges_and_its_minimum_balance_does_not(
    app: Application,
) -> laravel::Result<()> {
    let (user, _) = subscriber(&app).await?;
    user.features().activate(app::features::forecast).await?;
    let account = Account::query()
        .filter(Account::user_id.eq(user.id))
        .first()
        .await?
        .expect("the account");

    for (setting, kept) in [
        (json!({ "included": true }), false),
        (json!({ "included": false }), false),
        (json!({ "minimum_balance": 10_000 }), true),
    ] {
        let request = app
            .patch(format!("/forecast/accounts/{}", account.id))
            .json(setting.clone());

        assert_eq!(still_kept_after(&user, request).await?, kept, "{setting}");
    }

    Ok(())
}
