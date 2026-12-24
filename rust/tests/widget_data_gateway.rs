//! `App\Services\Widgets\Gateway\WidgetDataGateway`, ported from
//! `tests/Feature/Widgets/Gateway/WidgetDataGatewayTest.php`. What each endpoint answers is compared
//! with PHP's in `widget_data_parity.rs`.

use crate::support::QueryLog;
use crate::support::logs::Logs;
use app::models::{Account, CreditCardDetail, Space, Transaction, User, WidgetDefinition};
use app::services::widgets::endpoints::ENDPOINTS;
use app::services::widgets::gateway::{Answer, resolve};
use app::services::widgets::variables::DashboardVariables;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::ToSpan;
use laravel::time::civil::date;
use serde_json::{Value, json};

const MAX_ROWS: usize = 150;

fn reading_150_rows_at_most() -> Application {
    app::testing::configure()
        .with_env("WIDGET_GATEWAY_MAX_ROWS", MAX_ROWS.to_string())
        .create()
}

fn with_two_calls_a_minute() -> Application {
    app::testing::configure()
        .with_env("WIDGET_GATEWAY_CALLS_PER_MINUTE", "2")
        .create()
}

fn with_three_calls_a_minute() -> Application {
    app::testing::configure()
        .with_env("WIDGET_GATEWAY_CALLS_PER_MINUTE", "3")
        .create()
}

fn october() -> DashboardVariables {
    DashboardVariables::new(date(2026, 10, 1), date(2026, 10, 31))
}

fn travel_to_october(app: &Application) -> laravel::Result<()> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);

    Ok(())
}

/// The calls of `data` resolved for October 2026, in order.
async fn answers(user: &User, data: Value) -> laravel::Result<Vec<Answer>> {
    let Value::Object(data) = data else {
        panic!("calls by key")
    };
    let calls: Vec<(String, Value)> = data.into_iter().collect();
    let answered = resolve(user, &calls, &october()).await?;
    assert!(answered.iter().map(|(key, _)| key).eq(calls.iter().map(|(key, _)| key)));

    Ok(answered.into_iter().map(|(_, answer)| answer).collect())
}

async fn answer(user: &User, call: Value) -> laravel::Result<Answer> {
    Ok(answers(user, json!({ "result": call })).await?.remove(0))
}

/// A user with `count` transactions, one a day up to 2026-10-05.
async fn with_transactions(count: usize) -> laravel::Result<(User, Vec<Transaction>)> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let mut transactions = Vec::with_capacity(count);
    let mut day = date(2026, 10, 5);
    for _ in 0..count {
        transactions.push(
            create!(Transaction::factory() { user_id: user.id, account_id: account.id, transaction_date: day }).await?,
        );
        day = day.checked_sub(1.day())?;
    }

    Ok((user, transactions))
}

fn ids(answer: &Answer) -> Vec<&str> {
    answer.body["data"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["id"].as_str().expect("an id"))
        .collect()
}

fn ids_of(transactions: &[Transaction]) -> Vec<String> {
    transactions
        .iter()
        .map(|transaction| transaction.id.to_string())
        .collect()
}

#[laravel::test]
async fn every_get_endpoint_of_the_api_is_registered(app: Application) {
    let mut routes: Vec<String> = app
        .routes()
        .iter()
        .filter(|route| route.methods.iter().any(|method| method == "GET"))
        .filter_map(|route| route.uri.trim_start_matches('/').strip_prefix("api/v1/"))
        // The API's description, outside the `api-v1` group, and the routes of the `test-hooks` feature.
        .filter(|path| *path != "openapi.json" && !path.starts_with("_test/"))
        .map(|path| format!("GET /{path}"))
        .collect();
    let mut registered: Vec<&str> = ENDPOINTS.iter().map(|endpoint| endpoint.name).collect();
    routes.sort();
    registered.sort_unstable();

    assert_eq!(registered, routes);
}

#[laravel::test]
async fn an_endpoint_that_is_not_registered_is_refused(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    assert_eq!(
        answer(&user, json!({ "endpoint": "GET /users" })).await?.to_json(),
        json!({ "status": 404, "body": { "message": "GET /users is not available to widgets.", "code": "unknown_endpoint" } })
    );
    let delete =
        json!({ "endpoint": "DELETE /transactions/{transaction}", "params": { "transaction": laravel::str::uuid() } });
    assert_eq!(answer(&user, delete).await?.body["code"], "unknown_endpoint");

    Ok(())
}

#[laravel::test]
async fn invalid_parameters_get_the_apis_validation_errors(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let refused = answer(
        &user,
        json!({ "endpoint": "GET /analytics/net-worth", "params": { "from": "2026-10-31", "to": "2026-10-01", "granularity": "hourly" } }),
    )
    .await?;

    assert_eq!(
        refused.to_json(),
        json!({ "status": 422, "body": {
            "message": "The to field must be a date after or equal to from. (and 1 more error)",
            "errors": {
                "to": ["The to field must be a date after or equal to from."],
                "granularity": ["The selected granularity is invalid."],
            },
        } })
    );

    Ok(())
}

#[laravel::test]
async fn another_users_rows_are_not_read(_app: Application) -> laravel::Result<()> {
    let (_owner, transactions) = with_transactions(1).await?;
    let account = transactions[0].account_id;
    let budget = app::models::Budget::factory().create().await?;
    let stranger = User::factory().create().await?;

    assert_eq!(
        answer(&stranger, json!({ "endpoint": "GET /transactions" }))
            .await?
            .body["data"],
        json!([])
    );
    for call in [
        json!({ "endpoint": "GET /accounts/{account}", "params": { "account": account } }),
        json!({ "endpoint": "GET /budgets/{budget}", "params": { "budget": budget.id } }),
    ] {
        assert_eq!(answer(&stranger, call).await?.status, 404);
    }
    let aggregate = json!({ "endpoint": "GET /analytics/aggregate", "params": { "from": "2026-10-01", "to": "2026-10-31", "account_ids": [account] } });
    assert_eq!(
        answer(&stranger, aggregate).await?.body["errors"],
        json!({ "account_ids.0": ["The account_ids.0 is not an account of yours in this space."] })
    );

    Ok(())
}

#[laravel::test]
async fn another_members_rows_in_a_shared_space_are_not_read(_app: Application) -> laravel::Result<()> {
    let member = User::factory().create().await?;
    let owner = User::factory().create().await?;
    let space = create!(Space::factory() { owner_id: owner.id }).await?;
    space.add_member(&member, "member").await?;
    let owners_account = create!(Account::factory() { user_id: owner.id, space_id: space.id }).await?;
    create!(Transaction::factory() {
        user_id: owner.id,
        account_id: owners_account.id,
        space_id: space.id,
        transaction_date: date(2026, 10, 5),
    })
    .await?;
    let members_account = create!(Account::factory() { user_id: member.id, space_id: space.id }).await?;

    let accounts = answer(
        &member,
        json!({ "endpoint": "GET /accounts", "params": { "space": space.id } }),
    )
    .await?;
    assert_eq!(ids(&accounts), [members_account.id.to_string()]);
    let transactions = answer(
        &member,
        json!({ "endpoint": "GET /transactions", "params": { "space": space.id }, "paginate": "all" }),
    )
    .await?;
    assert_eq!(transactions.body, json!({ "data": [], "truncated": false }));
    let owners =
        json!({ "endpoint": "GET /accounts/{account}", "params": { "account": owners_account.id, "space": space.id } });
    assert_eq!(answer(&member, owners).await?.status, 404);

    Ok(())
}

/// PHP reads chunks of any size; here one is a page of the API, a hundred rows.
#[laravel::test(app = reading_150_rows_at_most)]
async fn a_whole_list_is_read_in_chunks_up_to_the_row_cap(_app: Application) -> laravel::Result<()> {
    let whole = json!({ "endpoint": "GET /transactions", "paginate": "all" });
    let (user, transactions) = with_transactions(MAX_ROWS + 1).await?;
    let expected = ids_of(&transactions);

    let past_the_cap = answer(&user, whole.clone()).await?;
    assert_eq!(past_the_cap.body["truncated"], true);
    assert_eq!(ids(&past_the_cap), expected[..MAX_ROWS]);

    // Exactly the cap: whole, as nothing was left out.
    transactions[MAX_ROWS].clone().delete().await?;
    let at_the_cap = answer(&user, whole.clone()).await?;
    assert_eq!(at_the_cap.body["truncated"], false);
    assert_eq!(ids(&at_the_cap), expected[..MAX_ROWS]);

    // Exactly one chunk.
    for transaction in &transactions[100..MAX_ROWS] {
        transaction.clone().delete().await?;
    }
    let one_chunk = answer(&user, whole).await?;
    assert_eq!(one_chunk.body["truncated"], false);
    assert_eq!(ids(&one_chunk), expected[..100]);

    Ok(())
}

#[laravel::test]
async fn reading_a_whole_list_still_validates_the_filters(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let refused = answer(
        &user,
        json!({ "endpoint": "GET /transactions", "params": { "from": "soon" }, "paginate": "all" }),
    )
    .await?;

    assert_eq!(refused.status, 422);

    Ok(())
}

#[laravel::test(app = with_two_calls_a_minute)]
async fn calls_past_the_gateways_own_limit_are_refused_per_user(app: Application) -> laravel::Result<()> {
    travel_to_october(&app)?;
    let user = User::factory().create().await?;
    let other = User::factory().create().await?;

    let answered = answers(
        &user,
        json!({
            "labels": { "endpoint": "GET /labels" },
            "categories": { "endpoint": "GET /categories" },
            "spaces": { "endpoint": "GET /spaces" },
        }),
    )
    .await?;

    assert_eq!(
        answered.iter().map(|answer| answer.status).collect::<Vec<_>>(),
        [200, 200, 429]
    );
    assert_eq!(answered[2].body["code"], "too_many_requests");
    assert_eq!(answered[2].body["retry_after"], 60);
    assert_eq!(answer(&other, json!({ "endpoint": "GET /labels" })).await?.status, 200);

    Ok(())
}

#[laravel::test(app = with_three_calls_a_minute)]
async fn a_call_repeated_within_one_resolution_is_read_and_counted_once_and_never_cached(
    app: Application,
) -> laravel::Result<()> {
    travel_to_october(&app)?;
    let user = User::factory().create().await?;
    let call = json!({ "endpoint": "GET /analytics/aggregate", "params": { "from": "2026-10-01", "to": "2026-10-31", "group_by": ["month"] } });
    let queries = QueryLog::start();

    answer(&user, call.clone()).await?;
    queries.take();
    answer(&user, call.clone()).await?;
    let for_one = queries.take().len();
    let twice = answers(
        &user,
        json!({
            "first": { "endpoint": "GET /analytics/aggregate", "params": { "from": "{{range.from}}", "to": "{{range.to}}", "group_by": ["month"] } },
            "second": { "endpoint": "GET /analytics/aggregate", "params": { "group_by": ["month"], "to": "2026-10-31", "from": "2026-10-01" } },
        }),
    )
    .await?;
    let for_two = queries.take().len();
    let past = answer(&user, call).await?;

    assert_eq!(twice[0], twice[1]);
    assert_eq!(twice[0].status, 200);
    assert!(for_one > 0);
    assert_eq!(for_two, for_one);
    assert_eq!(past.status, 429);

    Ok(())
}

/// A card whose statement frequency is none the app knows can't be read.
#[laravel::test]
async fn an_unexpected_error_is_a_500_for_that_call_only_and_is_reported(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let card = create!(Account::factory() { user_id: user.id, r#type: app::enums::AccountType::CreditCard }).await?;
    create!(CreditCardDetail::factory() { account_id: card.id }).await?;
    db::table("credit_card_details")
        .filter(db::col("account_id").eq(card.id.to_string()))
        .update(db::values! { statement_frequency: "exploded" })
        .await?;
    let logs = Logs::capture();

    let answered = answers(
        &user,
        json!({
            "cards": { "endpoint": "GET /analytics/credit-card-usage" },
            "labels": { "endpoint": "GET /labels" },
        }),
    )
    .await?;

    assert_eq!(
        answered[0].to_json(),
        json!({ "status": 500, "body": { "message": "Internal Server Error", "code": "internal_server_error" } })
    );
    assert_eq!(answered[1].status, 200);
    let reported = logs.reported();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(format!("{reported:?}").contains("exploded"), "{reported:?}");

    Ok(())
}

#[laravel::test]
async fn a_widget_read_logs_how_it_went_and_never_what_it_read(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().subscribed("active").create().await?;
    let widget = create!(WidgetDefinition::factory() { user_id: user.id }).await?;
    let calls = widget.manifest["data"].as_object().expect("the calls").len();
    let logs = Logs::capture();

    app.get(format!("/widgets/{}/data", widget.id))
        .acting_as(&user)
        .await
        .assert_ok();

    assert!(calls > 0);
    assert_eq!(
        logs.infos("User widget data read"),
        [json!({
            "source": "web",
            "widgets": "1",
            "calls": calls.to_string(),
            "failed_calls": "0",
            "truncated_calls": "0",
            "rate_limited_calls": "0",
        })]
    );

    Ok(())
}
