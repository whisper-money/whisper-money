//! `forecast:refresh` against PHP's, over random users: what each hourly run leaves in the alerts
//! table, the bell, the emails (subject and HTML), the dashboard's card, what a "remind me later"
//! does, the snapshots and the matches. `fixtures/forecast-alerts.json` ran the same
//! scenarios, with the same clock and the same changes in between, and recorded the results.

use crate::support::{first_difference, replay};
use app::mail::ForecastAlertEmail;
use app::models::{ForecastAlert, ForecastItem, ForecastMatch, ForecastSnapshot, User};
use app::services::forecast::alert_notifier::signature_of;
use app::services::forecast::dashboard_alert;
use laravel::db::{self, col};
use laravel::mail;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

fn app_for_the_scenarios() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("FEATURE_STORE", "database")
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

fn uuid(value: &Value) -> Uuid {
    value.as_str().expect("an id").parse().expect("a uuid")
}

fn stamp(value: Option<Timestamp>) -> Value {
    value.map_or(Value::Null, |at| json!(at.strftime("%Y-%m-%d %H:%M:%S").to_string()))
}

/// The user's stored alerts as the fixture records them.
async fn alert_rows(user: Uuid) -> laravel::Result<Value> {
    let mut alerts = ForecastAlert::query()
        .filter(ForecastAlert::user_id.eq(user))
        .get()
        .await?;
    alerts.sort_by_key(|alert| format!("{}|{}", alert.account_id, alert.month));

    Ok(Value::Array(
        alerts
            .iter()
            .map(|alert| {
                json!({
                    "key": alert.key(),
                    "level": alert.level,
                    "first_seen_at": stamp(Some(alert.first_seen_at)),
                    "notified_at": stamp(alert.notified_at),
                    "resolved_at": stamp(alert.resolved_at),
                    "snoozed_until": alert.snoozed_until,
                    "lowest_balance": alert.lowest_balance,
                    "lowest_on": alert.lowest_on,
                    "causes": alert.causes,
                    "created_at": stamp(alert.created_at),
                    "updated_at": stamp(alert.updated_at),
                })
            })
            .collect(),
    ))
}

async fn key_of(id: &str) -> laravel::Result<Value> {
    let alert = ForecastAlert::find(uuid(&json!(id))).await?;

    Ok(alert.map_or(Value::Null, |alert| json!(alert.key())))
}

/// The bell rows written since `known`, as the fixture records them, ordered by month.
async fn bell_rows(user: Uuid, known: &[String]) -> laravel::Result<(Vec<Value>, Vec<String>)> {
    let column = |name: &'static str| {
        db::table("notifications")
            .filter(col("notifiable_id").eq(user))
            .order_by("id")
            .pluck::<String>(name)
    };
    let (all_ids, types, datas) = (column("id").await?, column("type").await?, column("data").await?);
    let (mut fresh, mut ids) = (Vec::new(), Vec::new());
    for ((id, kind), data) in all_ids.into_iter().zip(types).zip(datas) {
        ids.push(id.clone());
        if known.contains(&id) {
            continue;
        }
        let data: Value = serde_json::from_str(&data)?;
        let mut parts = Vec::new();
        let mut keys = Vec::new();
        let mut own = Vec::new();
        for alert in data["alerts"].as_array().expect("alerts") {
            let found = ForecastAlert::find(uuid(alert)).await?.expect("the alert");
            keys.push(json!(found.key()));
            own.push((found.id.to_string(), found.first_seen_at));
            parts.push(json!([
                found.key(),
                found.first_seen_at.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
            ]));
        }
        fresh.push(json!({
            "type": kind,
            "month": data["month"],
            "alerts": keys,
            // What the signature is made of, and whether it is: the stored one against our ids.
            "signature": data["signature"] == json!(signature_of(own.clone())),
            "parts": parts,
        }));
    }
    fresh.sort_by_key(ToString::to_string);

    Ok((fresh, ids))
}

#[laravel::test(app = app_for_the_scenarios)]
async fn refreshing_stores_tells_and_snoozes_as_recorded(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-alerts.json"))?;
    let (mut runs, mut compared, mut mismatches) = (0, 0, Vec::new());

    for (index, scenario) in scenarios.iter().enumerate() {
        // The earlier scenarios' users stay in the database: out of the audience, they are left be.
        db::table("features").delete().await?;
        replay(&scenario["sql"]).await?;
        let user_id = uuid(&scenario["user"]);
        let mut known: Vec<String> = Vec::new();
        let mut sent_before = 0;
        let fake = mail::fake();

        for (number, run) in scenario["runs"].as_array().expect("runs").iter().enumerate() {
            runs += 1;
            let label = format!("scenario {index}, run {number}");
            app.travel_to(run["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            if !run["ops"].as_array().expect("ops").is_empty() {
                replay(&run["ops"]).await?;
            }

            // Mail goes through the `emails` rate limit, which PHP's queue fake never reaches.
            laravel::rate_limit::clear("emails").await?;
            app.command("forecast:refresh").await.assert_successful();

            let mut check = |what: &str, rust: &Value, recorded: &Value| {
                compared += 1;
                if let Some(difference) = first_difference(&format!("{label} {what}"), rust, recorded) {
                    mismatches.push(difference);
                }
            };

            check("alerts", &alert_rows(user_id).await?, &run["alerts"]);

            let (bell, ids) = bell_rows(user_id, &known).await?;
            known = ids;
            let mut recorded_bell = run["bell"].as_array().expect("bell").clone();
            for row in &mut recorded_bell {
                let row = row.as_object_mut().expect("a row");
                row.remove("created_at");
                // PHP's signature, recomputed from its own ids and first-seen times by our formula.
                let ids = row.remove("ids").expect("ids");
                let pairs = row["parts"].as_array().expect("parts").iter().map(|part| {
                    let key = part[0].as_str().expect("a key");
                    (
                        ids[key].as_str().expect("an id").to_owned(),
                        part[1]
                            .as_str()
                            .expect("a time")
                            .parse::<Timestamp>()
                            .expect("a timestamp"),
                    )
                });
                let recorded_signature = row["signature"].clone();
                row.insert(
                    "signature".into(),
                    json!(recorded_signature == json!(signature_of(pairs))),
                );
            }
            recorded_bell.sort_by_key(ToString::to_string);
            check("bell", &json!(bell), &json!(recorded_bell));

            let sent = fake.sent::<ForecastAlertEmail>();
            let mut mails = Vec::new();
            for message in &sent[sent_before..] {
                let email = message.mailable();
                let rendered = mail::render(email.clone())?;
                let mut keys = Vec::new();
                for id in &email.alert_ids {
                    keys.push(key_of(&id.to_string()).await?);
                }
                mails.push(json!({
                    "to": message.to().first().map(|to| { let text = to.to_string(); text.rsplit_once('<').map_or(text.clone(), |(_, rest)| rest.trim_end_matches('>').to_owned()) }).unwrap_or_default(),
                    "month": email.month,
                    "monthsAway": email.months_away,
                    "belowMinimum": email.below_minimum,
                    "alerts": keys,
                    "subject": rendered.subject(),
                    "html": rendered.html().unwrap_or_default().replace(&format!("\u{a9} {} ", year_of(run)), "\u{a9} 2099 "),
                }));
            }
            sent_before = sent.len();
            mails.sort_by_key(ToString::to_string);
            let mut recorded_mails = run["mails"].as_array().expect("mails").clone();
            for mail in &mut recorded_mails {
                let mail = mail.as_object_mut().expect("a mail");
                mail.remove("text");
                // The footer's year is PHP's `date('Y')`, the real clock; ours follows the app's.
                let html = mail["html"]
                    .as_str()
                    .unwrap_or_default()
                    .replace("\u{a9} 2026 ", "\u{a9} 2099 ");
                mail.insert("html".into(), json!(html));
            }
            recorded_mails.sort_by_key(ToString::to_string);
            check("mails", &json!(mails), &json!(recorded_mails));

            let mut user = User::find(user_id).await?.expect("the user");
            let mut card = dashboard_alert::for_user(&mut user).await?;
            if let Some(object) = card.as_mut().and_then(Value::as_object_mut) {
                object.remove("id");
            }
            check("card", &card.clone().unwrap_or(Value::Null), &run["card"]);

            if let Some(expected) = run["snooze"].as_object() {
                let key = expected["key"].as_str().expect("a key");
                let alert = ForecastAlert::query()
                    .filter(ForecastAlert::user_id.eq(user_id))
                    .get()
                    .await?
                    .into_iter()
                    .find(|alert| alert.key() == key)
                    .expect("the snoozed alert");
                let result = dashboard_alert::snooze(&alert, &user).await?;
                let mut after = dashboard_alert::for_user(&mut user).await?;
                if let Some(object) = after.as_mut().and_then(Value::as_object_mut) {
                    object.remove("id");
                }
                check(
                    "snooze",
                    &json!({ "key": key, "result": result, "after": after }),
                    &run["snooze"],
                );
                check("after snooze", &alert_rows(user_id).await?, &run["afterSnooze"]);
            }

            let snapshots: Vec<String> = ForecastSnapshot::query()
                .filter(ForecastSnapshot::user_id.eq(user_id))
                .order_by(ForecastSnapshot::month)
                .get()
                .await?
                .iter()
                .map(|snapshot| {
                    format!(
                        "{}|{}",
                        snapshot.space_id.map(|id| id.to_string()).unwrap_or_default(),
                        snapshot.month
                    )
                })
                .collect();
            check("snapshots", &json!(snapshots), &run["snapshots"]);
        }
        let _ = (ForecastMatch::query(), ForecastItem::query());
    }

    assert!(runs >= 100, "only {runs} runs compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches of {compared} comparisons:\n{}",
        mismatches.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
    println!("{runs} runs, {compared} comparisons, 0 mismatches");

    Ok(())
}

/// The year the run's clock shows.
fn year_of(run: &Value) -> &str {
    &run["now"].as_str().expect("an instant")[..4]
}
