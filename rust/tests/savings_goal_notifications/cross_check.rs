//! `savings-goals:generate-periods` against PHP's, over random users and month ends: what each run
//! closes, rings in the bell and prints, the reminder emails it sends (recipient, sender, subject,
//! HTML, text, the goals and periods they carry), and a reminder's delivery giving up.
//! `fixtures/savings-goal-notices.json` ran the same steps and recorded the results.

use crate::support::drip_replay::{output_lines, recorded_mail, restore, sorted};
use crate::support::first_difference;
use app::mail::MonthlySavingsGoalReminderEmail;
use app::models::SavingsGoalPeriod;
use app::services::savings_goals::notifier;
use laravel::db;
use laravel::mail::{self, MailFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::drip_replay::normalized;

fn app_as_recorded() -> Application {
    app::testing::configure()
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .create()
}

fn stamp(timestamp: Option<Timestamp>) -> Value {
    json!(timestamp.map(|at| at.strftime("%Y-%m-%d %H:%M:%S").to_string()))
}

async fn periods() -> laravel::Result<Value> {
    let periods = SavingsGoalPeriod::query()
        .order_by(SavingsGoalPeriod::savings_goal_id)
        .order_by(SavingsGoalPeriod::month)
        .get()
        .await?;

    Ok(json!(
        periods
            .into_iter()
            .map(|period| json!({
                "savings_goal_id": period.savings_goal_id,
                "month": period.month.to_string(),
                "resolved_target_amount": period.resolved_target_amount,
                "income_base": period.income_base,
                "closed_at": stamp(period.closed_at),
                "closed_notified_at": stamp(period.closed_notified_at),
                "reminder_notified_at": stamp(period.reminder_notified_at),
            }))
            .collect::<Vec<_>>()
    ))
}

async fn bell() -> laravel::Result<Value> {
    let rows = || db::table("notifications").order_by("id");
    let kinds = rows().pluck::<String>("type").await?;
    let users = rows().pluck::<String>("notifiable_id").await?;
    let data = rows().pluck::<String>("data").await?;
    let mut bell = Vec::new();
    for ((kind, user), data) in kinds.into_iter().zip(users).zip(data) {
        bell.push(json!({ "type": kind, "notifiable_id": user, "data": serde_json::from_str::<Value>(&data)? }));
    }

    Ok(sorted(bell))
}

/// Periods by goal and month, as the generator names them: each side opens its own, under ids of
/// its own.
async fn period_keys(ids: &[Uuid]) -> laravel::Result<Vec<String>> {
    let mut keys: Vec<String> = SavingsGoalPeriod::query()
        .filter(SavingsGoalPeriod::id.is_in(ids.to_vec()))
        .get()
        .await?
        .into_iter()
        .map(|period| format!("{} {}", period.savings_goal_id, period.month))
        .collect();
    keys.sort();

    Ok(keys)
}

async fn period_ids(keys: &[String]) -> laravel::Result<Vec<Uuid>> {
    let mut ids = Vec::new();
    for key in keys {
        let (goal, month) = key.split_once(' ').expect("a goal and a month");
        let period = SavingsGoalPeriod::query()
            .filter(
                SavingsGoalPeriod::savings_goal_id.eq(goal.parse::<Uuid>()?)
                    & SavingsGoalPeriod::month.eq(month.parse::<laravel::time::civil::Date>()?),
            )
            .first()
            .await?;
        ids.extend(period.map(|period| period.id));
    }

    Ok(ids)
}

async fn mails(fake: &MailFake) -> laravel::Result<Value> {
    let address = |address: &laravel::mail::Address| json!([address.email(), address.name()]);
    let mut mails = Vec::new();
    for sent in fake.sent::<MonthlySavingsGoalReminderEmail>() {
        let email = sent.mailable();
        let claimed = period_keys(&email.period_ids).await?;
        mails.push(json!({
                    "to": sent.to().first().map(address),
                    "from": address(sent.from()),
                    "subject": sent.subject(),
                    "html": normalized(sent.html().unwrap_or_default()),
                    "text": normalized(sent.text().unwrap_or_default()),
                    "goals": email.goals.iter().map(|(name, percent)| json!({ "name": name, "percent": percent })).collect::<Vec<_>>(),
                    "days_left": email.days_left,
                    "claimed": claimed,
                }));
    }

    Ok(sorted(mails))
}

/// PHP's recording of a step, the parts it left out (unchanged since the step before) filled in.
fn expected(step: &Value, last: &mut (Value, Value)) -> Value {
    if !step["bell"].is_null() {
        last.0 = sorted(step["bell"].as_array().expect("bell").clone());
    }
    if !step["periods"].is_null() {
        last.1 = step["periods"].clone();
    }
    let mails: Vec<Value> = step["mails"]
        .as_array()
        .expect("mails")
        .iter()
        .cloned()
        .map(|mail| {
            let mut mail = recorded_mail(mail);
            mail.as_object_mut().expect("a mail").remove("headers");
            mail
        })
        .collect();
    let mut recorded = json!({ "mails": sorted(mails), "bell": last.0, "periods": last.1 });
    if let Some(output) = step["output"].as_str() {
        recorded["output"] = json!(output_lines(output));
    }

    recorded
}

#[laravel::test(app = app_as_recorded)]
async fn month_ends_are_announced_and_reminded_as_recorded(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("../fixtures/savings-goal-notices.json"))?;
    let (mut compared, mut mails_compared, mut mismatches) = (0, 0, Vec::new());

    for (index, scenario) in scenarios.iter().enumerate() {
        let mut last = (Value::Null, Value::Null);
        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            app.travel_to(step["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            // Only the tables written to between the runs; the others carry on from the last step.
            let changed = step["sql"].as_object().expect("tables");
            let tables: Vec<&str> = changed.keys().map(String::as_str).collect();
            let rows: Vec<Value> = changed.values().filter(|rows| !rows.is_null()).cloned().collect();
            restore(&tables, &json!(rows)).await?;
            laravel::rate_limit::clear("emails").await?;

            let fake = mail::fake();
            let mut rust = json!({});
            match step["kind"].as_str().expect("a kind") {
                "command" => {
                    let result = app.command("savings-goals:generate-periods").await;
                    result.assert_successful();
                    rust["output"] = json!(output_lines(&format!("{}{}", result.error_output(), result.output())));
                }
                "give up" => {
                    let keys: Vec<String> = serde_json::from_value(step["given_up"].clone())?;
                    notifier::release_reminders(&period_ids(&keys).await?).await?;
                }
                other => panic!("no step {other}"),
            }
            rust["mails"] = mails(&fake).await?;
            rust["bell"] = bell().await?;
            rust["periods"] = periods().await?;

            let recorded = expected(step, &mut last);
            compared += 1;
            mails_compared += recorded["mails"].as_array().map_or(0, Vec::len);
            if let Some(difference) = first_difference(&format!("scenario {index}, step {number}"), &rust, &recorded) {
                mismatches.push(difference);
            }
        }
    }

    assert!(compared >= 1000, "only {compared} steps compared");
    assert!(mails_compared >= 100, "only {mails_compared} reminders compared");
    assert!(
        mismatches.is_empty(),
        "{} of {compared} steps differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}
