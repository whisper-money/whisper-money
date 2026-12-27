//! `/api/v1/savings-goals`: what the PHP suite (`tests/Feature/Api/V1/SavingsGoalsTest.php`)
//! can't check against this app, and where Rust answers input PHP fails on.

use app::models::{Label, PersonalAccessToken, SavingsGoal, User};
use app::services::savings_goals::periods::{self, Targets};
use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;

use crate::support::QueryLog;

async fn writer(user: &User) -> laravel::Result<String> {
    let abilities = vec!["api:read".to_owned(), "api:write".to_owned()];
    let (_, plain) = PersonalAccessToken::issue(user, "api", abilities, None).await?;

    Ok(format!("Bearer {plain}"))
}

/// An edit sending the values the goal already has writes nothing, as Eloquent's `update()` of a
/// clean model doesn't, its label included: `updated_at` stays. A name changed in case alone is
/// a change, of the goal and its label.
#[laravel::test]
async fn an_edit_that_changes_nothing_leaves_the_goal_and_its_label_untouched(app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
    let bearer = writer(&user).await?;
    let created = app
        .post("/api/v1/savings-goals")
        .header("authorization", &bearer)
        .json(json!({
            "name": "Emergency fund",
            "kind": "monthly",
            "monthly_target_type": "amount",
            "monthly_target_amount": 30_000,
            "notify_on_month_end_reminder": true,
        }))
        .await;
    created.assert_status(201);
    let goal = SavingsGoal::query()
        .filter(SavingsGoal::user_id.eq(user.id))
        .first()
        .await?
        .or_abort(500)?;
    let label_id = goal.label_id.or_abort(500)?;
    for table in ["savings_goals", "labels"] {
        let id = if table == "labels" { label_id } else { goal.id };
        db::table(table)
            .filter(db::col("id").eq(id))
            .update(db::values! { updated_at: "2026-01-01 00:00:00" })
            .await?;
    }

    app.patch(format!("/api/v1/savings-goals/{}", goal.id))
        .header("authorization", &bearer)
        .json(json!({
            "name": "Emergency fund",
            "monthly_target_type": "amount",
            "monthly_target_amount": "30000",
            "notify_on_month_end_reminder": 1,
        }))
        .await
        .assert_ok()
        .assert_json_path("data.updated_at", json!("2026-01-01T00:00:00+00:00"));
    let label = Label::find_or_fail(label_id).await?;
    assert_eq!(
        label.updated_at.map(|moment| moment.to_string()),
        Some("2026-01-01T00:00:00Z".to_owned())
    );

    app.patch(format!("/api/v1/savings-goals/{}", goal.id))
        .header("authorization", &bearer)
        .json(json!({ "name": "emergency fund" }))
        .await
        .assert_ok()
        .assert_json_path("data.name", json!("emergency fund"));
    assert_eq!(Label::find_or_fail(label_id).await?.name, "emergency fund");

    Ok(())
}

/// PHP reads the kind with `(string)` to pick the rules, which fails on a list ("Array to string
/// conversion", a 500): here it is a kind like any other invalid one.
#[laravel::test]
async fn a_kind_sent_as_a_list_is_refused(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.post("/api/v1/savings-goals")
        .header("authorization", &writer(&user).await?)
        .json(json!({ "name": "Fund", "kind": ["monthly"], "target_amount": 100 }))
        .await
        .assert_status(422)
        .assert_json_path("errors.kind.0", json!("The selected kind is invalid."));
    assert!(
        SavingsGoal::query()
            .filter(SavingsGoal::user_id.eq(user.id))
            .first()
            .await?
            .is_none()
    );

    Ok(())
}

async fn opened_monthly_goal(user: &User) -> laravel::Result<()> {
    let mut goal = SavingsGoal::factory().monthly(30_000).recycle(user).create().await?;
    goal.load(SavingsGoal::user).await?;
    periods::advance(&mut Targets::default(), &goal).await?;

    Ok(())
}

#[laravel::test]
async fn a_page_of_goals_takes_the_same_queries_however_many_it_holds(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-10-15T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory() { currency_code: "EUR" }).await?;
    let bearer = writer(&user).await?;
    let log = QueryLog::start();
    let queries_for = async |goals: usize| {
        log.take();
        let response = app.get("/api/v1/savings-goals").header("authorization", &bearer).await;
        response.assert_ok();
        assert_eq!(response.json()["data"].as_array().map(Vec::len), Some(goals));

        // The cache table aside: a monthly goal reads its income target from the cache.
        let mut queries = log.take();
        queries.retain(|sql| !sql.contains("`cache`"));
        queries
    };

    opened_monthly_goal(&user).await?;
    create!(SavingsGoal::factory() { user_id: user.id }).await?;
    // The first request also resolves the token.
    queries_for(2).await;
    let two = queries_for(2).await;
    for _ in 0..2 {
        opened_monthly_goal(&user).await?;
        create!(SavingsGoal::factory() { user_id: user.id }).await?;
    }
    let six = queries_for(6).await;

    assert_eq!(six.len(), two.len(), "{six:#?}");

    Ok(())
}
