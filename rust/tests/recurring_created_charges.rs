//! The recurring charges the user creates: what is proposed for some transactions, and the charge
//! from being created until it is deleted.

use app::enums::{RecurringLinkSource, RecurringLinkStatus};
use app::models::concerns::SoftDeletes;
use app::models::{Account, ForecastRecurringCharge, ForecastRecurringLink, Space, Transaction, User};
use app::services::forecast::recurring;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::recurring_links::{World, account_of, monthly, pay, world};

const SITE: &str = "Pago en ACMEAPP.COM CITY US";
const TRIAL: &str = "Pago en ACMEAPP* TRIAL OVER";
const URL: &str = "/forecast/recurring-charges";

/// Three yearly payments no detector joins: two wordings, and the oldest out of the history.
async fn acmeapp(world: &World) -> laravel::Result<[Transaction; 3]> {
    Ok([
        pay(&world.account, "2027-01-02", -14582, SITE).await?,
        pay(&world.account, "2026-01-02", -14053, TRIAL).await?,
        pay(&world.account, "2024-11-26", -14053, TRIAL).await?,
    ])
}

fn ids(transactions: &[&Transaction]) -> Vec<Uuid> {
    transactions.iter().map(|transaction| transaction.id).collect()
}

async fn preview(app: &Application, user: &User, transactions: &[&Transaction]) -> TestResponse {
    app.post(format!("{URL}/preview"))
        .acting_as(user)
        .json(json!({ "transaction_ids": ids(transactions) }))
        .await
}

fn yearly(transactions: &[&Transaction]) -> Value {
    json!({
        "transaction_ids": ids(transactions),
        "name": "Acmeapp",
        "frequency": "yearly",
        "amount": 14582,
        "next_charge_on": "2028-01-02",
        "last_charged_on": "2027-01-02",
        "kind": "subscription",
    })
}

async fn store(app: &Application, user: &User, body: &Value) -> TestResponse {
    app.post(URL).acting_as(user).json(body).await
}

/// The panel's only charge, worked out again.
async fn only_charge(world: &World) -> laravel::Result<Value> {
    recurring::forget(world.user.id, world.space_id).await?;
    let mut panel = world.panel().await?;
    assert_eq!(panel["charges"].as_array().map(Vec::len), Some(1), "{panel}");

    Ok(panel["charges"][0].take())
}

fn travel(app: &Application, day: &str) -> laravel::Result<()> {
    app.travel_to(format!("{day}T12:00:00Z").parse::<Timestamp>()?);

    Ok(())
}

async fn rows() -> laravel::Result<(u64, u64)> {
    Ok((
        ForecastRecurringCharge::query().count().await?,
        ForecastRecurringLink::query().count().await?,
    ))
}

#[laravel::test]
async fn a_charge_nobody_detects_is_proposed_created_and_goes_on_by_itself(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let [site, trial, oldest] = acmeapp(&world).await?;
    // Kept without it, which creating it has to forget.
    assert_eq!(world.panel().await?["charges"], json!([]));

    let proposal = preview(&app, &world.user, &[&site, &trial]).await.assert_ok().json();
    let key = proposal["key"].as_str().expect("a key").to_owned();
    assert_eq!(
        proposal,
        json!({
            "key": key,
            "name": "Acmeapp",
            "frequency": "yearly",
            "amount": 14582,
            "currencyCode": "EUR",
            "lastChargedOn": "2027-01-02",
            "nextChargeOn": "2028-01-02",
            "accountId": world.account.id,
            "accountName": world.account.name,
            "count": 3,
            "concepts": [
                { "name": SITE, "count": 1, "firstDate": "2027-01-02", "lastDate": "2027-01-02" },
                { "name": TRIAL, "count": 2, "firstDate": "2024-11-26", "lastDate": "2026-01-02" },
            ],
        })
    );
    assert_eq!(rows().await?, (0, 0));

    store(&app, &world.user, &yearly(&[&site, &trial]))
        .await
        .assert_redirect();

    let panel = world.panel().await?;
    assert_eq!(
        panel["totals"],
        json!([{ "currencyCode": "EUR", "monthly": 1215, "yearly": 14582 }])
    );
    assert_eq!(panel["unreviewedCount"], 0);
    let charge = &panel["charges"][0];
    for (field, value) in [
        ("key", json!(key)),
        ("name", json!("Acmeapp")),
        ("frequency", json!("yearly")),
        ("amount", json!(14582)),
        ("lastChargedOn", json!("2027-01-02")),
        ("nextChargeOn", json!("2028-01-02")),
        ("transactionIds", json!(ids(&[&oldest, &trial, &site]))),
        ("kind", json!("subscription")),
        ("isNew", json!(false)),
        ("createdByUser", json!(true)),
    ] {
        assert_eq!(charge[field], value, "{field}");
    }
    let detail = app
        .get(format!("{URL}/{key}"))
        .acting_as(&world.user)
        .await
        .assert_ok()
        .json();
    assert_eq!(detail["createdByUser"], true);
    assert_eq!(detail["canLinkConcepts"], true);
    assert_eq!(detail["transactions"].as_array().map(Vec::len), Some(3));
    let link = world.links().await?.remove(0);
    assert_eq!(
        detail["concepts"],
        json!([
            { "id": null, "name": SITE, "firstDate": "2027-01-02", "lastDate": "2027-01-02", "count": 1, "source": null },
            { "id": link.id, "name": TRIAL, "firstDate": "2024-11-26", "lastDate": "2026-01-02", "count": 2, "source": "user" },
        ])
    );

    // Overdue, it stays; paid, at another price, it goes on with what the user saved.
    travel(&app, "2028-03-01")?;
    assert_eq!(only_charge(&world).await?["nextChargeOn"], "2028-01-02");
    pay(&world.account, "2028-01-03", -15900, TRIAL).await?;
    let paid = only_charge(&world).await?;
    assert_eq!(paid["nextChargeOn"], "2029-01-02");
    assert_eq!(paid["lastChargedOn"], "2028-01-03");
    assert_eq!(paid["amount"], 14582);
    assert_eq!(paid["transactionIds"].as_array().map(Vec::len), Some(4));

    // Its main concept has no link; the other one leaves with its payments.
    world.unlink(&app, &link).await.assert_redirect();
    let left = only_charge(&world).await?;
    assert_eq!(left["transactionIds"], json!([site.id]));
    assert_eq!(left["createdByUser"], true);

    Ok(())
}

#[laravel::test]
async fn one_payment_is_enough_and_a_second_in_the_period_does_not_move_the_date(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    let payment = pay(&world.account, "2026-12-31", -999, "Pago en ACMEAPP* TRIAL OVER").await?;

    let proposal = preview(&app, &world.user, &[&payment]).await.assert_ok().json();
    assert_eq!(proposal["name"], "Acmeapp");
    assert_eq!(proposal["frequency"], json!(null));
    assert_eq!(proposal["nextChargeOn"], json!(null));
    assert_eq!(proposal["lastChargedOn"], "2026-12-31");

    let mut body = yearly(&[&payment]);
    body["frequency"] = json!("monthly");
    body["next_charge_on"] = json!("2027-01-31");
    body["kind"] = json!(null);
    store(&app, &world.user, &body).await.assert_redirect();
    let charge = only_charge(&world).await?;
    assert_eq!(charge["transactionIds"], json!([payment.id]));
    assert_eq!(charge["kind"], json!(null));

    for (day, next) in [
        ("2027-01-10", "2027-01-31"),
        ("2027-01-30", "2027-02-28"),
        ("2027-02-03", "2027-02-28"),
        ("2027-03-02", "2027-03-31"),
        ("2027-06-15", "2027-06-30"),
        // July and August are missing, and this one pays September's.
        ("2027-09-29", "2027-10-31"),
    ] {
        travel(&app, day)?;
        pay(&world.account, day, -999, TRIAL).await?;
        assert_eq!(only_charge(&world).await?["nextChargeOn"], next, "paid on {day}");
    }

    Ok(())
}

#[laravel::test]
async fn the_frequency_is_told_from_the_usual_gap(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    for (name, days, frequency, next) in [
        (
            "WEEKLY",
            &["2026-12-18", "2026-12-25", "2027-01-01"][..],
            json!("weekly"),
            json!("2027-01-08"),
        ),
        (
            "MONTHLY",
            &["2026-11-04", "2026-12-07"],
            json!("monthly"),
            json!("2027-01-07"),
        ),
        (
            "QUARTERLY",
            &["2026-07-02", "2026-10-01"],
            json!("quarterly"),
            json!("2027-01-01"),
        ),
        // It stopped long ago: the next one is still to come.
        (
            "STOPPED",
            &["2026-03-10", "2026-04-10"],
            json!("monthly"),
            json!("2027-01-10"),
        ),
        ("SAMEDAY", &["2026-12-10", "2026-12-10"], json!(null), json!(null)),
        ("FORTNIGHT", &["2026-12-10", "2026-12-25"], json!(null), json!(null)),
    ] {
        let mut last = None;
        for day in days {
            last = Some(pay(&world.account, day, -1000, name).await?);
        }
        let proposal = preview(&app, &world.user, &[&last.expect("a payment")])
            .await
            .assert_ok()
            .json();
        assert_eq!(
            (&proposal["frequency"], &proposal["nextChargeOn"]),
            (&frequency, &next),
            "{name}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn what_cannot_make_a_charge_is_refused_with_its_reason(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let payment = pay(&world.account, "2027-01-02", -14582, SITE).await?;
    let other = account_of(&world.user).await?;
    let elsewhere = pay(&other, "2027-01-02", -500, "ACME BOOKS").await?;
    let income = pay(&world.account, "2027-01-01", 5000, "ACME REFUND").await?;
    let sent = pay(&world.account, "2026-12-20", -70000, "SAVINGS").await?;
    pay(&other, "2026-12-20", 70000, "SAVINGS").await?;
    let wordless = pay(&world.account, "2026-12-20", -2999, "00012345").await?;
    let left_out = account_of(&world.user).await?;
    let uncovered = pay(&left_out, "2027-01-02", -500, "ACME BOOKS").await?;
    create!(app::models::ForecastAccountSetting {
        account_id: left_out.id,
        included: false,
    })
    .await?;
    let gym = monthly(&world, &["2026-10", "2026-11", "2026-12"], "ACME GYM").await?;
    let in_the_gym = Transaction::query()
        .filter(Transaction::description.eq("ACME GYM"))
        .first()
        .await?
        .expect("a payment");

    for (picked, reason) in [
        (vec![&payment, &elsewhere], "several accounts"),
        (vec![&payment, &income], "not of income or transfers"),
        (vec![&sent], "not of income or transfers"),
        (vec![&payment, &wordless], "no words"),
        (vec![&uncovered], "accounts of your forecast"),
        (vec![&payment, &in_the_gym], "“ACME GYM”"),
    ] {
        let in_a_charge = reason == "“ACME GYM”";
        for response in [
            preview(&app, &world.user, &picked).await,
            store(&app, &world.user, &yearly(&picked)).await,
        ] {
            assert_eq!(response.status().as_u16(), 422, "{reason}");
            let mut body = response.json();
            assert!(body["message"].as_str().unwrap_or_default().contains(reason), "{body}");
            let errors = body["errors"].take();
            let message = errors["transaction_ids"][0].as_str().unwrap_or_default();
            assert!(message.contains(reason), "{reason}: {errors}");
            let key = if in_a_charge { json!([gym.key()]) } else { Value::Null };
            assert_eq!(errors["charge_key"], key, "{reason}");
        }
    }

    store(&app, &world.user, &yearly(&[&payment])).await.assert_redirect();
    store(&app, &world.user, &yearly(&[&payment]))
        .await
        .assert_invalid(&["transaction_ids", "charge_key"]);
    let mut wrong = yearly(&[&payment]);
    for (field, value) in [
        ("name", json!("")),
        ("frequency", json!("once")),
        ("amount", json!(0)),
        ("next_charge_on", json!("soon")),
        ("kind", json!("not_recurring")),
    ] {
        wrong[field] = value;
    }
    store(&app, &world.user, &wrong)
        .await
        .assert_invalid(&["name", "frequency", "amount", "next_charge_on", "kind"]);
    assert_eq!(rows().await?, (1, 0));

    Ok(())
}

#[laravel::test]
async fn a_created_charge_is_edited_and_what_was_paid_since_still_counts(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let [site, trial, _] = acmeapp(&world).await?;
    store(&app, &world.user, &yearly(&[&site, &trial]))
        .await
        .assert_redirect();
    let key = only_charge(&world).await?["key"].as_str().expect("a key").to_owned();
    let edited = json!({
        "name": "Acmeapp Pro",
        "frequency": "semiannual",
        "amount": 15900,
        "next_charge_on": "2027-07-02",
        "last_charged_on": "2027-01-02",
        "kind": "fixed",
    });
    let put = async |body: &Value| app.put(format!("{URL}/{key}")).acting_as(&world.user).json(body).await;

    put(&edited).await.assert_redirect();
    let panel = world.panel().await?;
    let charge = &panel["charges"][0];
    for (field, value) in [
        ("name", "Acmeapp Pro"),
        ("frequency", "semiannual"),
        ("nextChargeOn", "2027-07-02"),
        ("kind", "fixed"),
    ] {
        assert_eq!(charge[field], value, "{field}");
    }
    assert_eq!((&charge["amount"], &charge["yearly"]), (&json!(15900), &json!(31800)));

    // The panel the user edits from was kept before this payment.
    travel(&app, "2027-07-02")?;
    world.panel().await?;
    pay(&world.account, "2027-07-02", -15900, SITE).await?;
    put(&edited).await.assert_redirect();
    assert_eq!(only_charge(&world).await?["nextChargeOn"], "2028-01-02");
    // Or the list was worked out again with the payment while the form was open.
    put(&edited).await.assert_redirect();
    assert_eq!(only_charge(&world).await?["nextChargeOn"], "2028-01-02");

    put(&json!({ "name": "", "kind": null })).await.assert_invalid(&[
        "name",
        "frequency",
        "amount",
        "next_charge_on",
        "last_charged_on",
    ]);

    Ok(())
}

#[laravel::test]
async fn a_charge_paid_at_the_end_of_the_month_keeps_its_day(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    travel(&app, "2027-02-01")?;
    let payment = pay(&world.account, "2027-01-31", -999, TRIAL).await?;
    let mut body = yearly(&[&payment]);
    for (field, value) in [
        ("frequency", "monthly"),
        ("next_charge_on", "2027-02-28"),
        ("last_charged_on", "2027-01-31"),
    ] {
        body[field] = json!(value);
    }
    store(&app, &world.user, &body).await.assert_redirect();
    let key = only_charge(&world).await?["key"].as_str().expect("a key").to_owned();

    // Only the name changes, from a page that shows 28 February.
    body["name"] = json!("Acmeapp Pro");
    app.put(format!("{URL}/{key}"))
        .acting_as(&world.user)
        .json(&body)
        .await
        .assert_redirect();
    travel(&app, "2027-03-01")?;
    pay(&world.account, "2027-02-28", -999, TRIAL).await?;
    let charge = only_charge(&world).await?;
    assert_eq!(
        (&charge["name"], &charge["nextChargeOn"]),
        (&json!("Acmeapp Pro"), &json!("2027-03-31"))
    );

    Ok(())
}

#[laravel::test]
async fn an_old_payment_counts_by_what_the_bank_called_it(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let latest = pay(&world.account, "2027-01-02", -999, SITE).await?;
    let mut renamed = pay(&world.account, "2024-01-02", -999, "My app").await?;
    update!(renamed {
        source_description: Some(SITE)
    })
    .await?;
    let mut by_creditor = pay(&world.account, "2023-01-02", -999, "00012345").await?;
    update!(by_creditor {
        creditor_name: Some(SITE)
    })
    .await?;

    store(&app, &world.user, &yearly(&[&latest])).await.assert_redirect();

    let charge = only_charge(&world).await?;
    assert_eq!(charge["transactionIds"], json!(ids(&[&by_creditor, &renamed, &latest])));

    Ok(())
}

#[laravel::test]
async fn a_deleted_charge_leaves_its_payments_and_goes_back_to_what_is_detected(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    let [site, trial, _] = acmeapp(&world).await?;
    store(&app, &world.user, &yearly(&[&site, &trial]))
        .await
        .assert_redirect();
    // By now the detector would find it, and lists it once.
    for month in ["2027-02", "2027-03", "2027-04"] {
        pay(&world.account, &format!("{month}-02"), -14582, SITE).await?;
    }
    travel(&app, "2027-04-03")?;
    let charge = only_charge(&world).await?;
    assert_eq!(charge["createdByUser"], true);
    assert_eq!(charge["transactionIds"].as_array().map(Vec::len), Some(6));
    let url = format!("{URL}/{}", charge["key"].as_str().expect("a key"));

    app.delete(&url).acting_as(&world.user).await.assert_redirect();

    let detected = only_charge(&world).await?;
    assert_eq!(detected["key"], charge["key"]);
    assert_eq!(detected["createdByUser"], false);
    assert_eq!(
        (&detected["name"], &detected["frequency"]),
        (&json!(SITE), &json!("monthly"))
    );
    assert_eq!(detected["kind"], "subscription");
    assert_eq!(rows().await?, (0, 0));
    assert_eq!(
        Transaction::query().filter(Transaction::not_deleted()).count().await?,
        6
    );
    // Only what the user created can be changed or deleted.
    app.delete(&url).acting_as(&world.user).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn ids_and_keys_of_others_do_not_exist(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let payment = pay(&world.account, "2027-01-02", -14582, SITE).await?;
    let space = create!(Space::factory() { owner_id: world.user.id }).await?;
    let in_another_space = create!(Account::factory() { user_id: world.user.id, space_id: Some(space.id) }).await?;
    let stranger = User::find(User::factory().onboarded().create().await?.id)
        .await?
        .unwrap();

    for account in [account_of(&stranger).await?, in_another_space] {
        let theirs = pay(&account, "2027-01-02", -14582, SITE).await?;
        preview(&app, &world.user, &[&payment, &theirs])
            .await
            .assert_not_found();
        store(&app, &world.user, &yearly(&[&payment, &theirs]))
            .await
            .assert_not_found();
    }
    assert_eq!(rows().await?, (0, 0));

    store(&app, &world.user, &yearly(&[&payment])).await.assert_redirect();
    let url = format!("{URL}/{}", only_charge(&world).await?["key"].as_str().expect("a key"));
    let mut body = yearly(&[]);
    body.as_object_mut().expect("an object").remove("transaction_ids");
    app.put(&url).acting_as(&stranger).json(&body).await.assert_not_found();
    app.delete(&url).acting_as(&stranger).await.assert_not_found();
    let mut charge = ForecastRecurringCharge::query().first().await?.expect("the charge");
    update!(charge {
        space_id: Some(space.id)
    })
    .await?;
    app.put(&url)
        .acting_as(&world.user)
        .json(&body)
        .await
        .assert_not_found();
    app.delete(&url).acting_as(&world.user).await.assert_not_found();
    assert_eq!(rows().await?, (1, 0));

    Account::query()
        .filter(Account::id.eq(world.account.id))
        .delete()
        .await?;
    assert_eq!(rows().await?, (0, 0));

    Ok(())
}

#[laravel::test]
async fn a_created_charge_the_bank_rewords_is_linked_and_never_taken_by_another(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    // It stopped when the created one started, under a word they share.
    monthly(&world, &["2026-09", "2026-10", "2026-11", "2026-12"], "ACMEAPP BASIC").await?;
    let payment = pay(&world.account, "2027-01-02", -2999, "ACMEAPP STUDIO").await?;
    let mut body = yearly(&[&payment]);
    body["name"] = json!("Studio");
    body["frequency"] = json!("monthly");
    body["amount"] = json!(2999);
    body["next_charge_on"] = json!("2027-02-02");
    store(&app, &world.user, &body).await.assert_redirect();

    travel(&app, "2027-01-06")?;
    recurring::forget(world.user.id, world.space_id).await?;
    let panel = world.panel().await?;
    assert_eq!(panel["suggestions"], json!([]));
    assert!(world.links().await?.is_empty());

    pay(&world.account, "2027-02-02", -2999, "STUDIO SUITE").await?;
    travel(&app, "2027-02-06")?;
    let charge = only_charge(&world).await?;
    let link = world.links().await?.remove(0);
    assert_eq!(
        (link.source, link.status),
        (RecurringLinkSource::Auto, RecurringLinkStatus::Linked)
    );
    assert_eq!(
        (&charge["name"], &charge["nextChargeOn"]),
        (&json!("Studio"), &json!("2027-03-02"))
    );
    assert_eq!(charge["changedConcept"]["linkId"], json!(link.id));

    Ok(())
}

#[laravel::test]
async fn a_charge_linked_to_another_by_hand_comes_back_when_unlinked(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let gym = monthly(&world, &["2026-09", "2026-10", "2026-11", "2026-12"], "ACME GYM").await?;
    let payment = pay(&world.account, "2027-01-02", -2999, SITE).await?;
    store(&app, &world.user, &yearly(&[&payment])).await.assert_redirect();

    world.link(&app, &gym.key(), &payment).await.assert_redirect();
    assert_eq!(only_charge(&world).await?["key"], json!(gym.key()));

    world.unlink(&app, &world.links().await?[0]).await.assert_redirect();
    let panel = world.panel().await?;
    assert_eq!(panel["charges"].as_array().map(Vec::len), Some(2));

    // It doesn't go away with the other one either.
    world.link(&app, &gym.key(), &payment).await.assert_redirect();
    travel(&app, "2027-04-01")?;
    let left = only_charge(&world).await?;
    assert_eq!(
        (&left["name"], &left["transactionIds"]),
        (&json!("Acmeapp"), &json!([payment.id]))
    );

    Ok(())
}
