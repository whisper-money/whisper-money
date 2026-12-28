//! Payments Stripe can't collect, against PHP's: the month `fixtures/dunning-by-php.php` put random
//! users through, taken again here from the same rows with Stripe giving the same answers, comparing
//! what each webhook, email and run of the daily reminders answers, asks Stripe, queues, sends and
//! leaves in the invoices, and what the team's Discord channel is told.

use app::events::WebhookReceived;
use app::jobs::drip::{SendPaymentActionRequiredEmailJob, SendPaymentFailedEmailJob};
use app::listeners::post_stripe_event_to_discord;
use app::mail::drip::{PaymentActionRequiredEmail, PaymentFailedEmail};
use app::models::{FailedInvoice, User};
use app::parity::PortOf;
use laravel::event::Queued;
use laravel::http::client as http;
use laravel::mail;
use laravel::queue::{self, QueueFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::drip_replay::{logs, mails_of, output_lines, php_mail, restore, sorted};
use crate::support::provider_replay::{compared, rows};
use crate::support::replay;
use crate::support::stripe_replay::{seen, stripe_answering_after};

const FIXTURE: &str = include_str!("fixtures/dunning-by-php.json");

const DISCORD: &str = "https://discord.test/webhook";

const TABLES: [&str; 7] = [
    "users",
    "user_settings",
    "subscriptions",
    "subscription_items",
    "failed_invoices",
    "user_mail_logs",
    "suppressed_email_addresses",
];

fn app_with(drip: bool) -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("DRIP_EMAILS_ENABLED", if drip { "true" } else { "false" })
        .with_env("DEMO_EMAIL", "demo@whisper.money")
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .with_env("DISCORD_WEBHOOK_URL", DISCORD)
        .with_env("CASHIER_CURRENCY", "eur")
        .with_env("STRIPE_SECRET", "sk_test_cross_check")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .with_env("STRIPE_WEBHOOK_SECRET", "")
        .create()
}

fn drip_on() -> Application {
    app_with(true)
}

fn drip_off() -> Application {
    app_with(false)
}

/// The dunning emails a step queued, as the fixture names them.
fn pushed(fake: &QueueFake) -> Vec<Value> {
    macro_rules! pushed_of {
        ($job:ty) => {
            fake.pushed::<$job>().into_iter().map(|pushed| {
                json!({
                    "class": <$job>::STORED_CLASS,
                    "user": pushed.job().user.id.to_string(),
                    "invoice": pushed.job().invoice.stripe_invoice_id,
                    "step": pushed.job().step.as_str(),
                    "delay": pushed.delay().as_secs(),
                    "queue": pushed.queue(),
                })
            })
        };
    }

    pushed_of!(SendPaymentFailedEmailJob)
        .chain(pushed_of!(SendPaymentActionRequiredEmailJob))
        .collect()
}

async fn invoices() -> laravel::Result<Value> {
    let time = |column: &str| format!("'{column}', DATE_FORMAT({column}, '%Y-%m-%d %H:%i:%s')");
    let plain = |column: &str| format!("'{column}', {column}");
    let columns = [
        "user_id",
        "stripe_invoice_id",
        "stripe_subscription_id",
        "amount_due",
        "currency",
        "billing_interval",
        "is_first_charge_after_trial",
        "attempt_count",
        "payment_intent_id",
    ]
    .map(plain)
    .into_iter()
    .chain(
        [
            "first_failed_at",
            "next_payment_attempt_at",
            "action_required_at",
            "resolved_at",
            "created_at",
            "updated_at",
        ]
        .map(time),
    )
    .collect::<Vec<_>>()
    .join(", ");
    let mut found = rows(format!(
        "SELECT CAST(COALESCE(JSON_ARRAYAGG(JSON_OBJECT({columns})), JSON_ARRAY()) AS CHAR) FROM failed_invoices"
    ))
    .await?;
    found.sort_by_key(|row| row["stripe_invoice_id"].to_string());

    Ok(json!(found))
}

/// What the step itself answers: a webhook's status, the messages to Discord, the command's output.
async fn act(app: &Application, step: &Value, body: &str) -> laravel::Result<Value> {
    Ok(match step["kind"].as_str().expect("a kind") {
        "webhook" => {
            let response = app
                .post("/stripe/webhook")
                .body(body.to_owned())
                .header("Content-Type", "application/json; charset=utf-8")
                .await;
            json!(response.status().as_u16())
        }
        "discord" => {
            let payload = serde_json::from_str(body)?;
            let job = Queued::<post_stripe_event_to_discord>::new(WebhookReceived { payload });
            app.job(job).await.assert_succeeded();
            Value::Null
        }
        "job" => {
            let id = step["job"]["invoice"].as_str().expect("an invoice");
            let invoice = FailedInvoice::query()
                .filter(FailedInvoice::stripe_invoice_id.eq(id))
                .first()
                .await?;
            let invoice = invoice.expect("the invoice");
            let user = User::find(invoice.user_id).await?.expect("the user");
            let step_named = serde_json::from_value(step["job"]["step"].clone())?;
            let class = step["job"]["class"].as_str().expect("a class");
            let result = if class == SendPaymentFailedEmailJob::STORED_CLASS {
                let job = SendPaymentFailedEmailJob {
                    user,
                    invoice,
                    step: step_named,
                };
                app.job(job).await
            } else {
                let job = SendPaymentActionRequiredEmailJob {
                    user,
                    invoice,
                    step: step_named,
                };
                app.job(job).await
            };
            // It fails only when Stripe can't be asked.
            if step["said"] == true {
                result.assert_succeeded();
            } else {
                result.assert_failed();
            }
            step["said"].clone()
        }
        "command" => {
            let result = app.command("email:payment-failed-reminders").await;
            result.assert_exit_code(0);
            json!(output_lines(&format!("{}{}", result.error_output(), result.output())))
        }
        other => panic!("no step {other}"),
    })
}

fn instant(step: &Value) -> Timestamp {
    step["now"]
        .as_str()
        .and_then(|now| now.parse().ok())
        .expect("an instant")
}

async fn replay_scenarios(app: &Application, drip: bool, at_least: usize) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(FIXTURE)?;
    let mut mismatches = Vec::new();
    let (mut steps, mut requests) = (0, 0);

    for (number, scenario) in scenarios.iter().enumerate() {
        if scenario["drip"] != drip {
            continue;
        }
        app.travel_to(instant(&scenario["steps"][0]));
        restore(&TABLES, &scenario["sql"]).await?;
        let mut body = "";
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        for (index, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            app.travel_to(instant(step));
            if step["kind"] == "change" {
                replay(&step["sql"]).await?;
                continue;
            }
            steps += 1;
            // The message to Discord is about the webhook just before it.
            body = step["body"].as_str().unwrap_or(body);
            // Mail goes through the `emails` rate limit, which PHP's mail fake never reaches.
            laravel::rate_limit::clear("emails").await?;

            let queue = queue::fake();
            let mailed = mail::fake();
            let discord = http::fake().with(DISCORD, http::response().status(204));
            let providers = stripe_answering_after(discord, &step["sent"]);
            let mut said = act(app, step, body).await?;

            let (announced, asked): (Vec<_>, Vec<_>) = providers
                .sent()
                .into_iter()
                .partition(|request| request.url() == DISCORD);
            if step["kind"] == "discord" {
                said = announced
                    .iter()
                    .map(|request| serde_json::from_slice::<Value>(request.body()))
                    .collect::<Result<_, _>>()?;
            }
            requests += asked.len();
            let mut mails = Vec::new();
            mails_of::<PaymentFailedEmail>(&mailed, &mut mails);
            mails_of::<PaymentActionRequiredEmail>(&mailed, &mut mails);
            let rust = json!({
                "said": said,
                "sent": asked.iter().map(seen).collect::<Vec<_>>(),
                "pushed": sorted(pushed(&queue)),
                "mails": sorted(mails),
                "invoices": invoices().await?,
                "logs": logs(user_id).await?,
            });

            // The replay runs the listener by hand, so that a webhook does queue it is checked here.
            if step["kind"] == "webhook" {
                let told = queue.pushed::<Queued<post_stripe_event_to_discord>>();
                assert_eq!(told.len(), 1, "a webhook queues the message to Discord once");
            }

            let list = |name: &str| step[name].as_array().expect("a list").clone();
            let expected = json!({
                "said": step["said"].as_str().map_or_else(|| step["said"].clone(), |output| json!(output_lines(output))),
                "sent": list("sent").into_iter().map(|mut request| {
                    request.as_object_mut().expect("a request").remove("answer");
                    request
                }).collect::<Vec<_>>(),
                "pushed": sorted(list("pushed")),
                "mails": sorted(list("mails").into_iter().map(php_mail).collect()),
                "invoices": step["invoices"],
                "logs": step["logs"],
            });
            let label = format!("scenario {number}, step {index} ({})", step["kind"]);
            compared(&label, &rust, &expected, &mut mismatches);
        }
    }

    eprintln!(
        "{steps} steps, {requests} requests to Stripe, {} mismatches",
        mismatches.len()
    );
    assert!(steps >= at_least, "only {steps} steps compared");
    assert!(
        mismatches.is_empty(),
        "{}",
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}

#[laravel::test(app = drip_on)]
async fn payments_that_fail_are_chased_as_php_chases_them(app: Application) -> laravel::Result<()> {
    replay_scenarios(&app, true, 1500).await
}

#[laravel::test(app = drip_off)]
async fn invoices_are_kept_but_nobody_is_written_to_with_the_drip_off_as_in_php(
    app: Application,
) -> laravel::Result<()> {
    replay_scenarios(&app, false, 20).await
}
