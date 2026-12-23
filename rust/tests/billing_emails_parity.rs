//! The emails about a trial that ends, a yearly plan that renews, a pause that is over and a
//! subscription that is gone, against PHP's: what `fixtures/billing-emails-by-php.php` put random users
//! through, taken again here from the same rows with Stripe giving the same answers, comparing what each
//! webhook, command and email answers, asks Stripe, queues, sends and logs.

use app::jobs::drip::{
    SendAnnualRenewalEmailJob, SendSubscriptionCancelledEmailJob, SendSubscriptionResumingEmailJob,
    SendTrialEndingCanceledEmailJob, SendTrialEndingEmailJob,
};
use app::mail::drip::{
    AnnualRenewalEmail, CancelledAfterPayingEmail, CancelledBeforePayingEmail, SubscriptionCancelledEmail,
    SubscriptionResumingEmail, TrialEndingCanceledEmail, TrialEndingEmail,
};
use app::models::{Subscription, User};
use app::parity::PortOf;
use laravel::db;
use laravel::mail;
use laravel::queue::{self, QueueFake};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::support::drip_replay::{logs, mails_of, output_lines, php_mail, restore, sorted};
use crate::support::provider_replay::compared;
use crate::support::replay;
use crate::support::stripe_replay::{seen, stripe_answering};

const FIXTURE: &str = include_str!("fixtures/billing-emails-by-php.json");

const TABLES: [&str; 20] = [
    "users",
    "user_settings",
    "subscriptions",
    "subscription_items",
    "user_mail_logs",
    "suppressed_email_addresses",
    "spaces",
    "space_user",
    "banks",
    "banking_connections",
    "accounts",
    "categories",
    "transactions",
    "automation_rules",
    "budgets",
    "labels",
    "label_transaction",
    "savings_goals",
    "achievements",
    // The claims on events and users, and the prices Stripe told.
    "cache",
];

fn app_with(drip: bool) -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("DRIP_EMAILS_ENABLED", if drip { "true" } else { "false" })
        .with_env("DEMO_EMAIL", "demo@whisper.money")
        .with_env("APP_NAME", "Whisper Money")
        .with_env("APP_URL", "https://app.test")
        .with_env("DISCORD_WEBHOOK_URL", "")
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

/// PHP had no French for the trial's end when this was recorded. It came with the discounted amounts
/// (#1653), whose port records this again.
fn without_french_trial_text(mut mail: Value) -> Value {
    let subject = mail["subject"].as_str().unwrap_or_default();
    if subject.starts_with("Votre essai gratuit se termine le") {
        mail["html"] = Value::Null;
        mail["text"] = Value::Null;
    }

    mail
}

/// The billing emails a step queued, as the fixture names them.
fn pushed(fake: &QueueFake) -> Vec<Value> {
    macro_rules! pushed_of {
        ($job:ty, |$it:ident| $said:expr) => {
            fake.pushed::<$job>().into_iter().map(|pushed| {
                let $it = pushed.job();
                let mut said = $said;
                said["class"] = json!(<$job>::PHP_CLASS);
                said["user"] = json!($it.user.id.to_string());
                said["delay"] = json!(pushed.delay().as_secs());
                said["queue"] = json!(pushed.queue());
                said
            })
        };
    }
    let charge = |at: Timestamp, amount: i64, currency: &str, subscription: Option<&str>| json!({ "at": at.as_second(), "amount": amount, "currency": currency, "subscription": subscription });
    let quiet = |at: Option<Timestamp>| json!({ "at": at.map(Timestamp::as_second), "amount": null, "currency": null, "subscription": null });

    pushed_of!(SendTrialEndingEmailJob, |job| charge(
        job.trial_ends_at,
        job.amount_in_cents,
        &job.currency,
        None
    ))
    .chain(pushed_of!(SendTrialEndingCanceledEmailJob, |job| quiet(Some(
        job.trial_ends_at
    ))))
    .chain(pushed_of!(SendAnnualRenewalEmailJob, |job| charge(
        job.renews_at,
        job.amount_in_cents,
        &job.currency,
        None
    )))
    .chain(pushed_of!(SendSubscriptionResumingEmailJob, |job| charge(
        job.resumes_at,
        job.amount_in_cents,
        &job.currency,
        Some(&job.subscription.stripe_id)
    )))
    .chain(pushed_of!(SendSubscriptionCancelledEmailJob, |job| quiet(None)))
    .collect()
}

/// Runs a queued email from the rows as they are now, as the queue reads them again. It `goes_well`
/// unless Stripe can't be asked.
async fn run(app: &Application, job: &Value, goes_well: bool) -> laravel::Result<()> {
    let user: Uuid = job["user"].as_str().expect("a user").parse()?;
    let user = User::find(user).await?.expect("the user");
    let at = || Timestamp::from_second(job["at"].as_i64().expect("a time")).expect("a time");
    let amount_in_cents = job["amount"].as_i64().unwrap_or_default();
    let currency = job["currency"].as_str().unwrap_or_default().to_owned();
    let class = job["class"].as_str().expect("a class");

    let result = if class == SendTrialEndingEmailJob::PHP_CLASS {
        let trial_ends_at = at();
        let job = SendTrialEndingEmailJob {
            user,
            trial_ends_at,
            amount_in_cents,
            currency,
        };
        app.job(job).await
    } else if class == SendTrialEndingCanceledEmailJob::PHP_CLASS {
        let trial_ends_at = at();
        app.job(SendTrialEndingCanceledEmailJob { user, trial_ends_at }).await
    } else if class == SendAnnualRenewalEmailJob::PHP_CLASS {
        let renews_at = at();
        let job = SendAnnualRenewalEmailJob {
            user,
            renews_at,
            amount_in_cents,
            currency,
        };
        app.job(job).await
    } else if class == SendSubscriptionResumingEmailJob::PHP_CLASS {
        let id = job["subscription"].as_str().expect("a subscription");
        let subscription = Subscription::query()
            .filter(Subscription::stripe_id.eq(id))
            .first()
            .await?
            .expect("the subscription");
        let resumes_at = at();
        let job = SendSubscriptionResumingEmailJob {
            user,
            subscription,
            resumes_at,
            amount_in_cents,
            currency,
        };
        app.job(job).await
    } else {
        assert_eq!(class, SendSubscriptionCancelledEmailJob::PHP_CLASS);
        app.job(SendSubscriptionCancelledEmailJob { user }).await
    };

    if goes_well {
        result.assert_succeeded();
    } else {
        result.assert_failed();
    }

    Ok(())
}

/// What the step itself answers: a webhook's status, the command's output, whether the job went well.
async fn act(app: &Application, step: &Value) -> laravel::Result<Value> {
    Ok(match step["kind"].as_str().expect("a kind") {
        "webhook" => {
            let response = app
                .post("/stripe/webhook")
                .body(step["body"].as_str().expect("a body").to_owned())
                .header("Content-Type", "application/json; charset=utf-8")
                .await;
            json!(response.status().as_u16())
        }
        "command" => {
            let command = step["command"].as_str().expect("a command");
            let command = step["emails"]
                .as_str()
                .map_or_else(|| command.to_owned(), |emails| format!("{command} \"{emails}\""));
            let result = app.command(&command).await;
            result.assert_exit_code(0);
            json!(output_lines(&format!("{}{}", result.output(), result.error_output())))
        }
        "job" => {
            run(app, &step["job"], step["said"] == true).await?;
            step["said"].clone()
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
    let (mut steps, mut requests, mut sent) = (0, 0, 0);

    for (number, scenario) in scenarios.iter().enumerate() {
        if scenario["drip"] != drip {
            continue;
        }
        app.travel_to(instant(&scenario["steps"][0]));
        restore(&TABLES, &scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        for (index, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            app.travel_to(instant(step));
            if step["kind"] == "change" {
                replay(&step["sql"]).await?;
                continue;
            }
            steps += 1;
            // Mail goes through the `emails` rate limit, which PHP's mail fake never reaches.
            laravel::rate_limit::clear("emails").await?;

            let queue = queue::fake();
            let mailed = mail::fake();
            let stripe = stripe_answering(&step["sent"]);
            let said = act(app, step).await?;

            let asked = stripe.sent();
            requests += asked.len();
            let mut mails = Vec::new();
            mails_of::<TrialEndingEmail>(&mailed, &mut mails);
            mails_of::<TrialEndingCanceledEmail>(&mailed, &mut mails);
            mails_of::<AnnualRenewalEmail>(&mailed, &mut mails);
            mails_of::<SubscriptionResumingEmail>(&mailed, &mut mails);
            mails_of::<SubscriptionCancelledEmail>(&mailed, &mut mails);
            mails_of::<CancelledBeforePayingEmail>(&mailed, &mut mails);
            mails_of::<CancelledAfterPayingEmail>(&mailed, &mut mails);
            sent += mails.len();
            let rust = json!({
                "said": said,
                "sent": asked.iter().map(seen).collect::<Vec<_>>(),
                "pushed": sorted(pushed(&queue)),
                "mails": sorted(mails.into_iter().map(without_french_trial_text).collect()),
                "logs": logs(user_id).await?,
            });

            let list = |name: &str| step[name].as_array().expect("a list").clone();
            let expected = json!({
                "said": step["said"].as_str().map_or_else(|| step["said"].clone(), |output| json!(output_lines(output))),
                "sent": list("sent").into_iter().map(|mut request| {
                    request.as_object_mut().expect("a request").remove("answer");
                    request
                }).collect::<Vec<_>>(),
                "pushed": sorted(list("pushed")),
                "mails": sorted(list("mails").into_iter().map(php_mail).map(without_french_trial_text).collect()),
                "logs": step["logs"],
            });
            let label = format!("scenario {number}, step {index} ({})", step["kind"]);
            compared(&label, &rust, &expected, &mut mismatches);
        }
    }

    eprintln!(
        "{steps} steps, {requests} requests to Stripe, {sent} emails, {} mismatches",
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
async fn billing_emails_go_out_as_php_sends_them(app: Application) -> laravel::Result<()> {
    replay_scenarios(&app, true, 500).await
}

#[laravel::test(app = drip_off)]
async fn no_billing_email_goes_out_with_the_drip_off_as_in_php(app: Application) -> laravel::Result<()> {
    replay_scenarios(&app, false, 5).await
}

fn without_a_queue() -> Application {
    app::testing::configure()
        .with_env("DRIP_EMAILS_ENABLED", "true")
        .with_env("STRIPE_WEBHOOK_SECRET", "")
        .with_env("QUEUE_CONNECTION", "database")
        .with_env("DB_QUEUE_TABLE", "no_such_jobs_table")
        .create()
}

/// Stripe sends a webhook again when it gets no 200, so an event whose email couldn't be queued must
/// not stay claimed.
#[laravel::test(app = without_a_queue)]
async fn an_email_that_cannot_be_queued_hands_its_event_back(_app: Application) -> laravel::Result<()> {
    let user = User::factory().subscribed("active").create().await?;
    User::query()
        .filter(User::id.eq(user.id))
        .update_values(db::values! { stripe_id: "cus_1" })
        .await?;
    let subscription = user.default_subscription().await?.expect("the subscription");
    let ends = laravel::now().timestamp().as_second() + 3 * 86_400;
    let trial = json!({ "customer": "cus_1", "trial_end": ends, "plan": { "amount": 599 } });
    let renewal = json!({
        "customer": "cus_1",
        "subscription": subscription.stripe_id,
        "amount_due": 5394,
        "lines": { "data": [{ "period": { "start": ends, "end": ends + 365 * 86_400 } }] },
    });
    let event = |object: &Value| json!({ "id": "evt_1", "data": { "object": object } });

    use app::services::billing_notices::{renewal_upcoming, subscription_deleted, trial_will_end};
    assert!(trial_will_end(&event(&trial)).await.is_err());
    assert!(renewal_upcoming(&event(&renewal)).await.is_err());
    assert!(subscription_deleted(&event(&trial)).await.is_err());

    assert_eq!(db::table("cache").count().await?, 0, "a claim was kept");

    Ok(())
}
