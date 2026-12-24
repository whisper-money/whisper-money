//! The dashboard's AI Connector notice against PHP: the users `fixtures/ai-connector-by-php.php` made up
//! open the dashboard, ask for the notice on each of their dashboards, poll the connection's status and
//! dismiss the notice, over the same rows. Every answer, the deferred groups, the flags a visit stores
//! and the dismissed user's row must be the same.

use std::collections::BTreeMap;

use app::models::User;
use laravel::cache;
use laravel::db::{self, col};
use laravel::http::client;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::support::{first_difference, replay};

/// Flags live in the `features` table, as in production, rather than the tests' memory store.
fn app_with_stored_flags() -> Application {
    app::testing::configure().with_env("FEATURE_STORE", "database").create()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().expect(key)
}

/// The notice on the dashboard `asked` names, as the page's follow-up request gets it.
async fn notice(app: &Application, user: &User, asked: &Value) -> Value {
    let uri = text(asked, "uri");
    let response = app
        .get(uri)
        .acting_as(user)
        .header("x-inertia", "true")
        .header("x-inertia-partial-component", "dashboard")
        .header("x-inertia-partial-data", "aiConnectorNotice")
        .await;
    let status = response.status().as_u16();
    let page: Value = if status == 200 { response.json() } else { Value::Null };
    let notice = page["props"].get("aiConnectorNotice");

    json!({ "uri": uri, "status": status, "has": notice.is_some(), "notice": notice })
}

async fn stored_flags(user: &User) -> laravel::Result<Value> {
    let rows: Vec<(String, String)> = db::table("features")
        .filter(col("scope").eq(format!("App\\Models\\User|{}", user.id)))
        .order_by("name")
        .select(["name", "value"])
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|(name, value)| (name, Value::String(value)))
        .collect::<Map<_, _>>()
        .into())
}

/// What the scenario's requests answer here, shaped as the fixture keeps PHP's answers.
async fn answers(app: &Application, user: &User, world: &Value) -> laravel::Result<Value> {
    let response = app.get("/dashboard").acting_as(user).await;
    let status = response.status().as_u16();
    let page = response.assert_inertia();
    let deferred = &page.page().metadata.deferred_props;
    let shared = page.prop("auth.user.ai_connector_notice_dismissed_at").cloned();
    let page = json!({ "status": status, "deferred": deferred, "dismissed_at": shared });
    let features = stored_flags(user).await?;

    let mut notices = Vec::new();
    for asked in world["notices"].as_array().expect("notices") {
        notices.push(notice(app, user, asked).await);
    }

    let mut answered = Vec::new();
    for request in [
        app.get("/dashboard/ai-connector/status"),
        app.post("/dashboard/ai-connector/dismiss"),
    ] {
        let response = request.acting_as(user).header("accept", "application/json").await;
        let is_json = response
            .header("content-type")
            .is_some_and(|kind| kind.contains("json"));
        answered.push(json!({
            "status": response.status().as_u16(),
            "location": response.header("location"),
            "body": if is_json { response.json() } else { Value::Null },
        }));
    }

    let (dismissed_at, updated_at): (Option<Timestamp>, Option<Timestamp>) = db::table("users")
        .filter(col("id").eq(user.id))
        .select(["ai_connector_notice_dismissed_at", "updated_at"])
        .first()
        .await?
        .expect("the user");
    let stored = |at: Option<Timestamp>| at.map(|at| at.strftime("%Y-%m-%d %H:%M:%S").to_string());
    let user = User::find(user.id).await?.expect("the user");

    Ok(json!({
        "page": page, "features": features, "notices": notices,
        "connection": answered[0], "dismissal": answered[1],
        "dismissed": { "ai_connector_notice_dismissed_at": stored(dismissed_at), "updated_at": stored(updated_at) },
        "after": notice(app, &user, &world["after"]).await,
    }))
}

#[laravel::test(app = app_with_stored_flags)]
async fn the_ai_connector_notice_answers_as_php_does(app: Application) -> laravel::Result<()> {
    // No rate is ever fetched: PHP had none but those stored either.
    let _rates = client::fake().with("*", client::response().status(404));
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/ai-connector-by-php.json"))?;
    let mut mismatches = Vec::new();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();

    for (index, world) in worlds.iter().enumerate() {
        app.travel_to(text(world, "at").parse::<Timestamp>()?);
        cache::flush().await?;
        // The shared accounts' addresses come up more than once.
        db::table("users").update(db::values! { email: db::raw!("id") }).await?;
        // Their ids are counted, so two scenarios may bring the same ones.
        for table in ["features", "personal_access_tokens"] {
            db::table(table).delete().await?;
        }
        replay(&world["sql"]).await?;
        let user = User::find(text(world, "user").parse::<Uuid>()?)
            .await?
            .expect("the user");

        let outcome = match &world["notices"][0] {
            asked if asked["has"] == false => "without the flag",
            asked if asked["notice"].is_null() => "not offered",
            asked if asked["notice"]["finding"].is_null() => "without a finding",
            _ => "with a finding",
        };
        *seen.entry(outcome).or_default() += 1;

        let rust = answers(&app, &user, world).await?;
        for (field, answer) in rust.as_object().expect("the answers") {
            // As text: two objects are equal whatever the order of their fields.
            let same = [answer, &world[field]].map(Value::to_string);
            if same[0] == same[1] {
                continue;
            }
            let difference = first_difference(field, answer, &world[field])
                .unwrap_or_else(|| "the same fields in another order".to_owned());
            mismatches.push(format!("#{index} {}: {difference}", text(world, "currency")));
        }
    }

    assert!(
        seen.len() == 4 && seen.values().all(|times| *times >= 5),
        "too few of some outcome to compare: {seen:?}"
    );
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
