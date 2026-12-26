//! The AI telling subscriptions from fixed costs among the recurring charges
//! (`RecurringChargeKindClassifier`, `ClassifyRecurringChargesJob`): the in-process tests of
//! `tests/Feature/Ai/ClassifyRecurringChargesTest.php`, Jev faked (no provider is ever reached).
//! `recurringChargesHistory()` books, on 26 Nov 2026, Mapfre (quarterly insurance), Basic Fit and
//! Netflix (monthly).

use std::collections::BTreeMap;

use app::enums::{AccountType, CategoryType, RecurringChargeKind, RecurringChargeKindSource};
use app::jobs::ai::ClassifyRecurringChargesJob;
use app::models::{Account, AccountBalance, Category, ForecastRecurringKind, Transaction, User};
use app::services::ai::recurring_kinds;
use app::services::forecast::recurring;
use laravel::http::client::{self as http, HttpFake, Request};
use laravel::model::create;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const JEV: &str = "api.typesafe.ai/*";

fn configured() -> Application {
    app::testing::configure()
        .with_env("TYPESAFE_API_KEY", "test-key")
        .with_env("AI_CATEGORIZATION_RECURRING_KIND_CONFIDENCE", "0.7")
        .create()
}

fn disabled() -> Application {
    app::testing::configure()
        .with_env("TYPESAFE_API_KEY", "test-key")
        .with_env("AI_CATEGORIZATION_ENABLED", "false")
        .create()
}

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

/// `beforeEach()`: it is 26 Nov 2026 and an AI-eligible user has `recurringChargesHistory()`.
async fn world(app: &Application) -> laravel::Result<(User, Uuid)> {
    app.travel_to("2026-11-26T12:00:00Z".parse::<Timestamp>()?);
    let user = User::factory().onboarded().create().await?;
    user.record_ai_consent().await?;
    // The personal space is provisioned after the insert: read the row back.
    let user = User::find(user.id).await?.expect("the user");
    let space_id = user.current_space_id.expect("a current space");
    recurring_charges_history(&user).await?;

    Ok((user, space_id))
}

async fn category_of(
    user: &User,
    kind: CategoryType,
    name: &str,
    parent: Option<&Category>,
) -> laravel::Result<Category> {
    create!(Category::factory() {
        user_id: user.id,
        r#type: kind,
        name: name,
        parent_id: parent.map(|parent| parent.id),
    })
    .await
}

async fn charge(
    account: &Account,
    on: &str,
    amount: i64,
    description: &str,
    category: &Category,
    names: (Option<&str>, Option<&str>),
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: Some(category.id),
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
        creditor_name: names.0,
        debtor_name: names.1,
    })
    .await
}

/// `recurringChargesHistory()`: a checking account paying a gym (45.00) and Netflix (14.99, then
/// 15.99) every month in "Leisure", a home insurance (300.00) every quarter, and transferring 500
/// to savings every month; it is also paid a salary.
async fn recurring_charges_history(user: &User) -> laravel::Result<()> {
    let checking = create!(Account::factory() {
        user_id: user.id,
        name: "Checking",
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;
    let savings = create!(Account::factory() {
        user_id: user.id,
        name: "Savings",
        r#type: AccountType::Savings,
        currency_code: "EUR",
    })
    .await?;
    create!(AccountBalance::factory() {
        account_id: checking.id,
        balance_date: day("2026-11-25"),
        balance: 500_000_i64,
    })
    .await?;

    let leisure = category_of(user, CategoryType::Expense, "Leisure", None).await?;
    let streaming = category_of(user, CategoryType::Expense, "Streaming", Some(&leisure)).await?;
    let insurance = category_of(user, CategoryType::Expense, "Insurance", None).await?;
    let salary = category_of(user, CategoryType::Income, "Salary", None).await?;
    let transfer = category_of(user, CategoryType::Transfer, "Transfer", None).await?;

    for month in [
        "2026-05", "2026-06", "2026-07", "2026-08", "2026-09", "2026-10", "2026-11",
    ] {
        let netflix = if month < "2026-10" { -1499 } else { -1599 };
        charge(
            &checking,
            &format!("{month}-02"),
            -4500,
            "GYM",
            &leisure,
            (Some("Basic Fit"), None),
        )
        .await?;
        charge(
            &checking,
            &format!("{month}-05"),
            netflix,
            "NETFLIX.COM",
            &streaming,
            (Some("Netflix"), None),
        )
        .await?;
        charge(
            &checking,
            &format!("{month}-01"),
            250_000,
            "NOMINA",
            &salary,
            (None, Some("ACME")),
        )
        .await?;
        charge(
            &checking,
            &format!("{month}-10"),
            -50_000,
            "TO SAVINGS",
            &transfer,
            (Some("Me"), None),
        )
        .await?;
        charge(
            &savings,
            &format!("{month}-10"),
            50_000,
            "FROM CHECKING",
            &transfer,
            (None, Some("Me")),
        )
        .await?;
    }
    for date in ["2026-02-12", "2026-05-12", "2026-08-12", "2026-11-12"] {
        charge(
            &checking,
            date,
            -30_000,
            "MAPFRE HOGAR",
            &insurance,
            (Some("Mapfre"), None),
        )
        .await?;
    }

    Ok(())
}

/// A choice and its confidence, or the status of a failed request.
type JevAnswer = Result<(&'static str, f64), u16>;

/// `fakeJevKinds()`: Jev's answer for each charge, by name: a choice and a confidence, or the
/// status of a failed request.
fn fake_jev_kinds(answers: &'static [(&'static str, JevAnswer)]) -> HttpFake {
    http::fake().with(JEV, move |request: &Request| {
        let body = request.data();
        let name = body["state"]["text"].as_str().unwrap_or_default();
        match answers
            .iter()
            .find(|(charge, _)| *charge == name)
            .map(|(_, answer)| answer)
        {
            Some(Ok((choice, confidence))) => {
                http::response().json(json!({ "answers": { "kind": { "choice": choice, "confidence": confidence } } }))
            }
            Some(Err(status)) => http::response().status(*status).json(json!([])),
            None => http::response().status(418),
        }
    })
}

/// `storedKinds()`: the kind and source stored for each charge, by name.
async fn stored_kinds(user: &User, space_id: Uuid) -> laravel::Result<BTreeMap<String, Value>> {
    let names: BTreeMap<String, String> = recurring::for_user(user.id, space_id, day("2026-11-26"))
        .await?
        .into_iter()
        .map(|charge| (charge.key, charge.name))
        .collect();

    Ok(ForecastRecurringKind::query()
        .filter(ForecastRecurringKind::user_id.eq(user.id))
        .get()
        .await?
        .into_iter()
        .map(|kind| {
            (
                names[&kind.charge_key].clone(),
                json!({ "kind": kind.kind, "source": kind.source }),
            )
        })
        .collect())
}

fn sent_body(request: &Request) -> Value {
    request.data()
}

#[laravel::test(app = configured)]
async fn it_stores_what_the_ai_says_each_charge_is_leaving_the_ones_it_is_not_sure_of_unclassified(
    app: Application,
) -> laravel::Result<()> {
    let (user, space_id) = world(&app).await?;
    let jev = fake_jev_kinds(&[
        ("Mapfre", Ok(("fixed", 0.92))),
        ("Netflix", Ok(("subscription", 0.97))),
        ("Basic Fit", Ok(("subscription", 0.55))),
    ]);

    ClassifyRecurringChargesJob {
        user: user.clone(),
        space_id,
    }
    .dispatch()
    .await?;

    assert_eq!(
        stored_kinds(&user, space_id).await?,
        BTreeMap::from([
            ("Basic Fit".to_owned(), json!({ "kind": null, "source": "ai" })),
            ("Mapfre".to_owned(), json!({ "kind": "fixed", "source": "ai" })),
            ("Netflix".to_owned(), json!({ "kind": "subscription", "source": "ai" })),
        ]),
    );
    jev.assert_sent(|request| {
        let body = sent_body(request);
        let criteria: Vec<&String> = body["questions"]["kind"]["criteria"]
            .as_object()
            .map(|criteria| criteria.keys().collect())
            .unwrap_or_default();

        body["state"]["text"] == "Mapfre"
            && body["state"]["category"] == "Insurance"
            && body["state"]["frequency"] == "quarterly"
            && criteria == ["subscription", "fixed", "unsure"]
    });
    jev.assert_sent(|request| {
        let body = sent_body(request);

        body["state"]["text"] == "Netflix" && body["state"]["category"] == "Leisure" && body["state"]["amount"] == 15.99
    });

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_never_asks_again_about_a_charge_the_user_or_the_ai_already_classified(
    app: Application,
) -> laravel::Result<()> {
    let (user, space_id) = world(&app).await?;
    let netflix = recurring::for_user(user.id, space_id, day("2026-11-26"))
        .await?
        .into_iter()
        .find(|charge| charge.name == "Netflix")
        .expect("the Netflix charge");
    create!(ForecastRecurringKind {
        user_id: user.id,
        charge_key: netflix.key,
        kind: Some(RecurringChargeKind::Fixed),
        source: RecurringChargeKindSource::User,
    })
    .await?;
    let jev = fake_jev_kinds(&[("Mapfre", Ok(("fixed", 0.9))), ("Basic Fit", Ok(("unsure", 0.9)))]);

    recurring_kinds::classify(&user, space_id).await?;
    recurring_kinds::classify(&user, space_id).await?;

    jev.assert_sent_count(2);
    assert_eq!(
        stored_kinds(&user, space_id).await?,
        BTreeMap::from([
            ("Basic Fit".to_owned(), json!({ "kind": null, "source": "ai" })),
            ("Mapfre".to_owned(), json!({ "kind": "fixed", "source": "ai" })),
            ("Netflix".to_owned(), json!({ "kind": "fixed", "source": "user" })),
        ]),
    );

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_stores_nothing_for_a_charge_whose_request_failed_so_the_next_visit_tries_it_again(
    app: Application,
) -> laravel::Result<()> {
    let (user, space_id) = world(&app).await?;
    let _jev = fake_jev_kinds(&[
        ("Mapfre", Err(422)),
        ("Netflix", Ok(("subscription", 0.9))),
        ("Basic Fit", Ok(("subscription", 0.9))),
    ]);

    recurring_kinds::classify(&user, space_id).await?;

    let stored = stored_kinds(&user, space_id).await?;
    assert!(stored.contains_key("Netflix") && stored.contains_key("Basic Fit"));
    assert!(!stored.contains_key("Mapfre"));

    Ok(())
}

#[laravel::test(app = disabled)]
async fn it_sends_nothing_for_a_user_the_ai_may_not_work_for(app: Application) -> laravel::Result<()> {
    let (user, space_id) = world(&app).await?;
    let jev = http::fake();

    ClassifyRecurringChargesJob { user, space_id }.dispatch().await?;

    jev.assert_nothing_sent();
    assert_eq!(ForecastRecurringKind::query().count().await?, 0);

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_runs_on_the_ai_queue_once_per_user_and_space_at_a_time(app: Application) -> laravel::Result<()> {
    let (user, space_id) = world(&app).await?;
    let queue = queue::fake();

    ClassifyRecurringChargesJob::dispatch_for(user.clone(), space_id).await?;
    ClassifyRecurringChargesJob::dispatch_for(user.clone(), space_id).await?;

    queue.assert_pushed_times::<ClassifyRecurringChargesJob>(1);
    queue.assert_pushed_where::<ClassifyRecurringChargesJob>(|job| {
        job.queue() == "ai" && job.user.id == user.id && job.space_id == space_id
    });

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_never_overwrites_a_charge_the_user_dismissed_as_not_recurring(app: Application) -> laravel::Result<()> {
    let (user, space_id) = world(&app).await?;
    let netflix = recurring::kept(&user, space_id)
        .await?
        .into_iter()
        .find(|charge| charge.name == "Netflix")
        .expect("the Netflix charge");
    create!(ForecastRecurringKind {
        user_id: user.id,
        charge_key: netflix.key,
        kind: Some(RecurringChargeKind::NotRecurring),
        source: RecurringChargeKindSource::User,
    })
    .await?;
    let jev = fake_jev_kinds(&[("Mapfre", Ok(("fixed", 0.9))), ("Basic Fit", Ok(("subscription", 0.9)))]);

    recurring_kinds::classify(&user, space_id).await?;

    jev.assert_sent_count(2);
    assert_eq!(
        stored_kinds(&user, space_id).await?["Netflix"],
        json!({ "kind": "not_recurring", "source": "user" })
    );

    Ok(())
}

#[laravel::test(app = configured)]
async fn it_never_stores_a_charge_as_not_recurring_whatever_the_ai_answers(app: Application) -> laravel::Result<()> {
    let (user, space_id) = world(&app).await?;
    let jev = fake_jev_kinds(&[
        ("Mapfre", Ok(("not_recurring", 0.99))),
        ("Netflix", Ok(("subscription", 0.97))),
        ("Basic Fit", Ok(("fixed", 0.9))),
    ]);

    recurring_kinds::classify(&user, space_id).await?;

    assert_eq!(
        stored_kinds(&user, space_id).await?["Mapfre"],
        json!({ "kind": null, "source": "ai" })
    );
    jev.assert_sent(|request| {
        let body = sent_body(request);

        body["questions"]["kind"]["criteria"].get("not_recurring").is_none()
    });

    Ok(())
}
