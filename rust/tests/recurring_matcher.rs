//! Recognizing by itself that the bank reworded a recurring charge: what is linked, what is asked
//! and what is left alone.

use app::enums::{RecurringChargeKind, RecurringChargeKindSource, RecurringLinkSource, RecurringLinkStatus};
use app::models::{Account, ForecastRecurringKind, Space};
use app::services::forecast::recurring;
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::recurring_links::{NEW, OLD, World, account_of, pay, reworded_youtube, world};

const MONTHS: [&str; 4] = ["2026-09", "2026-10", "2026-11", "2026-12"];

fn travel(app: &Application, day: &str) -> laravel::Result<()> {
    app.travel_to(format!("{day}T12:00:00Z").parse::<Timestamp>()?);

    Ok(())
}

/// A charge paid on the 2nd of the last months of 2026.
async fn paid_until_december(world: &World, amount: i64, description: &str) -> laravel::Result<()> {
    for month in MONTHS {
        pay(&world.account, &format!("{month}-02"), amount, description).await?;
    }

    Ok(())
}

/// The panel worked out again.
async fn fresh_panel(world: &World) -> laravel::Result<Value> {
    recurring::forget(world.user.id, world.space_id).await?;

    world.panel().await
}

fn suggestions(panel: &Value) -> &Vec<Value> {
    panel["suggestions"].as_array().expect("suggestions")
}

async fn reject(app: &Application, world: &World, suggestion: &Value) -> TestResponse {
    app.post("/forecast/recurring-charges/rejections")
        .acting_as(&world.user)
        .json(json!({ "key": suggestion["chargeKey"], "transaction_id": suggestion["transactionId"] }))
        .await
}

async fn accept(app: &Application, world: &World, suggestion: &Value) -> TestResponse {
    app.post("/forecast/recurring-charges/links")
        .acting_as(&world.user)
        .json(json!({ "key": suggestion["chargeKey"], "transaction_id": suggestion["transactionId"] }))
        .await
}

async fn say_not_recurring(world: &World, key: &str) -> laravel::Result<()> {
    create!(ForecastRecurringKind {
        user_id: world.user.id,
        space_id: Some(world.space_id),
        charge_key: key,
        kind: Some(RecurringChargeKind::NotRecurring),
        source: RecurringChargeKindSource::User,
    })
    .await?;

    Ok(())
}

async fn assert_left_alone(world: &World, case: &str) -> laravel::Result<()> {
    let panel = fresh_panel(world).await?;
    assert_eq!(panel["suggestions"], json!([]), "{case}");
    assert!(world.links().await?.is_empty(), "{case}");

    Ok(())
}

#[laravel::test]
async fn a_reworded_charge_is_linked_by_itself_and_keeps_its_kind(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    // The same bank, in the words of every other charge.
    paid_until_december(&world, -3990, "Pago en GIMNASIO").await?;
    pay(&world.account, "2027-01-02", -3990, "Pago en GIMNASIO").await?;
    let key = world.charges().await?[1].key.clone();
    create!(ForecastRecurringKind {
        user_id: world.user.id,
        space_id: Some(world.space_id),
        charge_key: key.clone(),
        kind: Some(RecurringChargeKind::Subscription),
        source: RecurringChargeKindSource::User,
    })
    .await?;

    // Due today: it may still arrive as always.
    assert_eq!(world.panel().await?["charges"][1]["changedConcept"], json!(null));
    assert!(world.links().await?.is_empty());

    travel(&app, "2027-01-06")?;
    let panel = world.panel().await?;
    let link = world.links().await?.remove(0);
    assert_eq!(
        (link.source, link.status),
        (RecurringLinkSource::Auto, RecurringLinkStatus::Linked)
    );
    let charge = &panel["charges"][1];
    assert_eq!(charge["key"], key.as_str());
    assert_eq!(charge["name"], OLD);
    assert_eq!(charge["kind"], "subscription");
    assert_eq!(charge["transactionIds"][4], json!(reworded.id));
    assert_eq!(
        charge["changedConcept"],
        json!({ "linkId": link.id, "name": NEW, "since": "2027-01-02" })
    );
    assert_eq!(panel["charges"][0]["changedConcept"], json!(null));
    assert_eq!(panel["suggestions"], json!([]));

    // The notice is gone in a month.
    travel(&app, "2027-02-06")?;
    for name in [NEW, "Pago en GIMNASIO"] {
        pay(
            &world.account,
            "2027-02-02",
            if name == NEW { -2999 } else { -3990 },
            name,
        )
        .await?;
    }
    let charge = &fresh_panel(&world).await?["charges"][1];
    assert_eq!((&charge["key"], &charge["changedConcept"]), (&json!(key), &json!(null)));

    Ok(())
}

#[laravel::test]
async fn an_undone_link_is_neither_made_again_nor_suggested(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    reworded_youtube(&world).await?;
    travel(&app, "2027-01-06")?;
    let id = world.panel().await?["charges"][0]["changedConcept"]["linkId"].clone();

    app.delete(format!(
        "/forecast/recurring-charges/links/{}",
        id.as_str().expect("a link")
    ))
    .acting_as(&world.user)
    .await
    .assert_redirect();

    for _ in 0..2 {
        let panel = fresh_panel(&world).await?;
        assert_eq!(panel["suggestions"], json!([]));
        assert_eq!(panel["charges"][0]["lastChargedOn"], "2026-12-03");
        assert_eq!(panel["charges"][0]["changedConcept"], json!(null));
    }
    assert_eq!(world.links().await?[0].status, RecurringLinkStatus::Rejected);

    Ok(())
}

#[laravel::test]
async fn an_app_opened_three_weeks_late_still_links(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    reworded_youtube(&world).await?;
    travel(&app, "2027-01-23")?;
    assert!(world.charges().await?.is_empty(), "it looks stopped");

    let panel = world.panel().await?;

    assert_eq!(panel["charges"][0]["name"], OLD);
    assert_eq!(panel["charges"][0]["nextChargeOn"], "2027-02-02");

    Ok(())
}

#[laravel::test]
async fn a_doubtful_match_is_asked_about_and_the_answer_is_kept(app: Application) -> laravel::Result<()> {
    for (new, amount, reason) in [
        ("Pago en Google YouTube", -3499, "price_changed"),
        ("Pago en ALPHABET", -2999, "same_amount_and_date"),
    ] {
        for accepted in [true, false] {
            // The charge has left the list by the 23rd.
            for (today, listed) in [("2027-01-06", 1), ("2027-01-23", 0)] {
                let world = world(&app).await?;
                paid_until_december(&world, -2999, OLD).await?;
                let first = pay(&world.account, "2027-01-02", amount, new).await?;
                travel(&app, today)?;

                let panel = world.panel().await?;
                assert!(world.links().await?.is_empty(), "{new}");
                assert_eq!(panel["charges"].as_array().map(Vec::len), Some(listed));
                let suggestion = suggestions(&panel)[0].clone();
                assert_eq!(
                    suggestion,
                    json!({
                        "chargeKey": recurring::RecurringCharge::key_of(world.account.id, "pago google youtubepremium"),
                        "chargeName": OLD,
                        "accountName": world.account.name,
                        "currencyCode": "EUR",
                        "chargeAmount": 2999,
                        "chargeLastDate": "2026-12-02",
                        "transactionId": first.id,
                        "conceptName": new,
                        "amount": -amount,
                        "date": "2027-01-02",
                        "reason": reason,
                    })
                );
                // The listed charge is unclassified, which counts too.
                assert_eq!(panel["unreviewedCount"], json!(1 + listed));
                assert_eq!(world.panel().await?, panel, "kept");

                if accepted {
                    accept(&app, &world, &suggestion).await.assert_redirect();
                } else {
                    reject(&app, &world, &suggestion).await.assert_redirect();
                }

                let panel = world.panel().await?;
                assert_eq!(panel["suggestions"], json!([]));
                let link = world.links().await?.remove(0);
                assert_eq!(link.source, RecurringLinkSource::User);
                if accepted {
                    assert_eq!(link.status, RecurringLinkStatus::Linked);
                    assert_eq!(panel["charges"][0]["nextChargeOn"], "2027-02-02");
                    assert_eq!(panel["charges"][0]["changedConcept"], json!(null));
                } else {
                    assert_eq!(link.status, RecurringLinkStatus::Rejected);
                }
            }
        }
    }

    Ok(())
}

#[laravel::test]
async fn two_charges_reworded_at_once_are_never_linked(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    paid_until_december(&world, -999, "GOOGLE*YOUTUBEPREMIUM").await?;
    paid_until_december(&world, -999, "GOOGLE*STORAGE").await?;
    pay(&world.account, "2027-01-02", -999, "Google YouTube").await?;
    pay(&world.account, "2027-01-02", -999, "Google One").await?;
    travel(&app, "2027-01-06")?;

    let panel = world.panel().await?;

    assert!(world.links().await?.is_empty());
    let asked = suggestions(&panel);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0]["chargeName"], "GOOGLE*YOUTUBEPREMIUM");
    assert_eq!(asked[0]["conceptName"], "Google YouTube");
    assert_eq!(asked[0]["reason"], "several_candidates");

    Ok(())
}

/// One due two days later may still be the one that was reworded.
#[laravel::test]
async fn a_charge_that_may_still_arrive_makes_the_others_doubtful(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    paid_until_december(&world, -2999, "GIMNASIO").await?;
    for month in MONTHS {
        pay(&world.account, &format!("{month}-04"), -2999, OLD).await?;
    }
    pay(&world.account, "2027-01-02", -2999, NEW).await?;

    travel(&app, "2027-01-05")?;
    assert_left_alone(&world, "the 5th").await?;
    travel(&app, "2027-01-08")?;
    assert_eq!(suggestions(&fresh_panel(&world).await?)[0]["chargeName"], OLD);

    Ok(())
}

#[laravel::test]
async fn a_question_about_a_deleted_payment_is_dropped(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    paid_until_december(&world, -2999, OLD).await?;
    let payment = pay(&world.account, "2027-01-02", -2999, "ALPHABET").await?;
    travel(&app, "2027-01-06")?;
    assert_eq!(suggestions(&world.panel().await?).len(), 1);

    app.delete(format!("/transactions/{}", payment.id))
        .acting_as(&world.user)
        .await;

    assert_eq!(world.panel().await?["suggestions"], json!([]));

    Ok(())
}

#[laravel::test]
async fn a_charge_gets_one_question_at_most(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    paid_until_december(&world, -2999, OLD).await?;
    pay(&world.account, "2027-01-03", -2999, "YOUTUBE MUSICA").await?;
    pay(&world.account, "2027-01-02", -2999, "YOUTUBEPREMIUM IRLANDA").await?;
    travel(&app, "2027-01-06")?;

    let panel = world.panel().await?;

    assert!(world.links().await?.is_empty());
    assert_eq!(suggestions(&panel).len(), 1);
    assert_eq!(suggestions(&panel)[0]["conceptName"], "YOUTUBEPREMIUM IRLANDA");

    Ok(())
}

#[laravel::test]
async fn an_ordinary_purchase_is_never_linked_and_hardly_ever_asked_about(app: Application) -> laravel::Result<()> {
    for (day, amount, description, asks) in [
        // Only words any charge may have.
        ("2027-01-02", -2999, "Pago en LIBRERIA CENTRAL", true),
        ("2027-01-02", -2999, "Compra tarjeta ZAPATERIA", true),
        ("2027-01-06", -2999, "Pago en LIBRERIA CENTRAL", false),
        ("2027-01-02", -2899, "Pago en LIBRERIA CENTRAL", false),
        ("2027-01-02", -4999, "Google YouTube", false),
        ("2027-01-15", -2999, "Google YouTube", false),
    ] {
        let world = world(&app).await?;
        paid_until_december(&world, -2999, OLD).await?;
        pay(&world.account, day, amount, description).await?;
        travel(&app, "2027-01-20")?;

        let panel = world.panel().await?;

        assert!(world.links().await?.is_empty(), "{description}");
        assert_eq!(
            suggestions(&panel).len(),
            usize::from(asks),
            "{day} {amount} {description}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn a_word_other_concepts_have_does_not_tell_a_charge(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    paid_until_december(&world, -999, "AMAZON PRIME").await?;
    pay(&world.account, "2026-10-20", -4210, "AMAZON MARKETPLACE").await?;
    pay(&world.account, "2027-01-02", -999, "AMAZON KINDLE").await?;
    travel(&app, "2027-01-06")?;

    let panel = world.panel().await?;

    assert!(world.links().await?.is_empty());
    assert_eq!(suggestions(&panel)[0]["reason"], "same_amount_and_date");

    Ok(())
}

#[laravel::test]
async fn nothing_happens_while_the_charge_is_still_paid_or_to_what_the_user_dismissed(
    app: Application,
) -> laravel::Result<()> {
    let still_paid = world(&app).await?;
    reworded_youtube(&still_paid).await?;
    pay(&still_paid.account, "2027-01-04", -2999, OLD).await?;

    let dismissed = world(&app).await?;
    reworded_youtube(&dismissed).await?;
    let key = dismissed.charge().await?.key;
    say_not_recurring(&dismissed, &key).await?;

    travel(&app, "2027-01-06")?;
    assert_left_alone(&still_paid, "still paid").await?;
    assert_left_alone(&dismissed, "dismissed").await?;

    // Dismissed once the question was already kept.
    let asked = world(&app).await?;
    paid_until_december(&asked, -2999, OLD).await?;
    pay(&asked.account, "2027-01-02", -2999, "ALPHABET").await?;
    travel(&app, "2027-01-06")?;
    let key = suggestions(&asked.panel().await?)[0]["chargeKey"].clone();
    say_not_recurring(&asked, key.as_str().expect("a key")).await?;
    assert_eq!(asked.panel().await?["suggestions"], json!([]));

    Ok(())
}

#[laravel::test]
async fn another_account_space_or_user_has_nothing_to_do_with_it(app: Application) -> laravel::Result<()> {
    let mine = world(&app).await?;
    paid_until_december(&mine, -2999, OLD).await?;
    let space = create!(Space::factory() { owner_id: mine.user.id }).await?;
    let same_space = account_of(&mine.user).await?;
    pay(&same_space, "2027-01-02", -2999, NEW).await?;
    let elsewhere = create!(Account::factory() { user_id: mine.user.id, space_id: Some(space.id) }).await?;
    pay(&elsewhere, "2027-01-02", -2999, NEW).await?;
    travel(&app, "2027-01-06")?;
    assert_left_alone(&mine, "another account").await?;

    // Nor can a stranger answer a question of mine.
    pay(&mine.account, "2027-01-02", -2999, "ALPHABET").await?;
    let suggestion = suggestions(&fresh_panel(&mine).await?)[0].clone();
    let stranger = world(&app).await?;
    reject(&app, &stranger, &suggestion).await.assert_not_found();
    accept(&app, &stranger, &suggestion).await.assert_not_found();
    assert!(mine.links().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_charge_reworded_twice_is_still_one(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    reworded_youtube(&world).await?;
    travel(&app, "2027-01-06")?;
    let key = world.panel().await?["charges"][0]["key"].clone();
    pay(&world.account, "2027-02-02", -2999, "YOUTUBE PREMIUM DUBLIN").await?;
    travel(&app, "2027-02-06")?;

    let charge = &fresh_panel(&world).await?["charges"][0];

    assert_eq!(charge["key"], key);
    assert_eq!(charge["changedConcept"]["name"], "YOUTUBE PREMIUM DUBLIN");
    assert_eq!(world.links().await?.len(), 2);

    Ok(())
}
