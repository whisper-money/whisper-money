//! The recurring charges offered to add a transaction to.

use app::enums::{AccountType, RecurringChargeKind, RecurringChargeKindSource};
use app::models::{Account, ForecastRecurringKind, Space, Transaction, User};
use app::services::forecast::recurring;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::recurring_links::{NEW, OLD, World, account_of, monthly, pay, reworded_youtube, world};

const AUTUMN: [&str; 4] = ["2026-09", "2026-10", "2026-11", "2026-12"];

fn url(transaction: &Transaction) -> String {
    format!("/transactions/{}/recurring-charges", transaction.id)
}

async fn candidates(app: &Application, world: &World, transaction: &Transaction) -> Value {
    app.get(url(transaction))
        .acting_as(&world.user)
        .await
        .assert_ok()
        .json()
}

fn names(candidates: &Value) -> Vec<&str> {
    let others = candidates["others"].as_array().expect("a list");

    others.iter().map(|charge| charge["name"].as_str().unwrap()).collect()
}

#[laravel::test]
async fn the_charge_it_looks_like_comes_first_then_the_rest_of_the_account(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    let other_account = account_of(&world.user).await?;
    for month in AUTUMN {
        pay(&world.account, &format!("{month}-05"), -3990, "GIMNASIO").await?;
        pay(&world.account, &format!("{month}-12"), -3500, "INTERNET").await?;
        pay(&world.account, &format!("{month}-18"), -1199, "DESCARTADO").await?;
        // Recognized only by its amount and day: it takes no others.
        pay(&world.account, &format!("{month}-20"), -4500, "00012345").await?;
        pay(&other_account, &format!("{month}-09"), -2999, "OTRA CUENTA").await?;
    }
    let charges = world.charges().await?;
    let key_of = |name: &str| charges.iter().find(|charge| charge.name == name).unwrap().key.clone();
    create!(ForecastRecurringKind {
        user_id: world.user.id,
        space_id: Some(world.space_id),
        charge_key: key_of("DESCARTADO"),
        kind: Some(RecurringChargeKind::NotRecurring),
        source: RecurringChargeKindSource::User,
    })
    .await?;

    let offered = candidates(&app, &world, &reworded).await;

    assert_eq!(
        offered["concept"],
        json!({ "transactionId": reworded.id, "sourceText": NEW, "count": 1, "charge": null })
    );
    assert_eq!(
        offered["match"],
        json!({
            "key": key_of(OLD),
            "name": OLD,
            "frequency": "monthly",
            "amount": 2999,
            "currencyCode": "EUR",
            "lastChargedOn": "2026-12-03",
            "reason": "same_amount",
        })
    );
    assert_eq!(names(&offered), ["GIMNASIO", "INTERNET"]);

    Ok(())
}

#[laravel::test]
async fn a_charge_that_left_the_list_lately_is_offered_and_takes_it(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    monthly(&world, &AUTUMN, "GIMNASIO").await?;
    app.travel_to("2027-02-20T12:00:00Z".parse::<Timestamp>()?);
    // Too far from the due date to be matched or asked about.
    let payment = pay(&world.account, "2027-01-12", -2999, NEW).await?;
    assert!(world.charges().await?.is_empty());
    assert_eq!(world.panel().await?["suggestions"], json!([]));

    let offered = candidates(&app, &world, &payment).await;
    assert_eq!(offered["match"], json!(null));
    assert_eq!(names(&offered), ["GIMNASIO"]);

    let key = offered["others"][0]["key"].as_str().unwrap();
    world
        .link(&app, key, &payment)
        .await
        .assert_invalid(&["transaction_id"]);

    let back = pay(&world.account, "2027-02-02", -2999, "GIMNASIO NUEVO").await?;
    world.link(&app, key, &back).await.assert_redirect();
    let charge = world.charge().await?;
    assert_eq!((charge.key.as_str(), charge.transaction_ids.len()), (key, 5));

    // Past the days the matcher looks back it is gone for good.
    let world = crate::recurring_links::world(&app).await?;
    let old = monthly(&world, &AUTUMN, "GIMNASIO").await?;
    app.travel_to("2027-03-20T12:00:00Z".parse::<Timestamp>()?);
    let late = pay(&world.account, "2027-03-02", -2999, NEW).await?;
    assert!(names(&candidates(&app, &world, &late).await).is_empty());
    world.link(&app, &old.key(), &late).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn one_already_in_a_charge_says_which_and_is_offered_the_others(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    let key = world.charge().await?.key;
    monthly(&world, &AUTUMN, "GIMNASIO").await?;
    recurring::forget(world.user.id, world.space_id).await?;
    world.link(&app, &key, &reworded).await.assert_redirect();

    let offered = candidates(&app, &world, &reworded).await;
    assert_eq!(
        offered["concept"]["charge"],
        json!({ "key": key, "name": OLD, "isLinked": true })
    );
    assert_eq!(offered["match"], json!(null));
    assert_eq!(names(&offered), ["GIMNASIO"]);

    // Nor does it lose its way back once that charge is out of the list.
    create!(ForecastRecurringKind {
        user_id: world.user.id,
        space_id: Some(world.space_id),
        charge_key: key.clone(),
        kind: Some(RecurringChargeKind::NotRecurring),
        source: RecurringChargeKindSource::User,
    })
    .await?;
    assert_eq!(
        candidates(&app, &world, &reworded).await["concept"]["charge"],
        offered["concept"]["charge"]
    );

    // The charge's own payment brings the concept linked to it too.
    let own = Transaction::query()
        .filter(Transaction::account_id.eq(world.account.id) & Transaction::description.eq(OLD))
        .first()
        .await?
        .expect("a payment");
    let concept = &candidates(&app, &world, &own).await["concept"];
    assert_eq!(concept["count"], 5);
    assert_eq!(concept["charge"], json!(null));

    Ok(())
}

#[laravel::test]
async fn nothing_is_offered_for_what_no_charge_takes(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    reworded_youtube(&world).await?;
    let space = create!(Space::factory() { owner_id: world.user.id }).await?;
    let elsewhere = create!(Account::factory() { user_id: world.user.id, space_id: Some(space.id) }).await?;
    let card = create!(Account::factory() { user_id: world.user.id, r#type: AccountType::CreditCard }).await?;
    for (account, date, amount, description, reason) in [
        (&world.account, "2027-01-02", 2999, "GOOGLE REFUND", "no_concept"),
        (&world.account, "2027-01-02", -2999, "00012345", "no_concept"),
        (&world.account, "2023-01-02", -2999, "HACE MUCHO", "out_of_history"),
        (&card, "2027-01-02", -2999, NEW, "account_left_out"),
        (&elsewhere, "2027-01-02", -2999, NEW, "other_space"),
    ] {
        let transaction = pay(account, date, amount, description).await?;
        assert_eq!(
            candidates(&app, &world, &transaction).await,
            json!({ "unavailable": reason, "concept": null, "match": null, "others": [] })
        );
    }

    let stranger = User::find(User::factory().onboarded().create().await?.id)
        .await?
        .unwrap();
    let transaction = pay(&account_of(&stranger).await?, "2027-01-02", -2999, NEW).await?;
    app.get(url(&transaction))
        .acting_as(&world.user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn one_older_than_the_history_stands_for_the_last_with_its_concept(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    monthly(&world, &AUTUMN, "NETFLIX").await?;
    let old = pay(&world.account, "2023-01-02", -2999, "NETFLIX").await?;

    let concept = &candidates(&app, &world, &old).await["concept"];

    assert_eq!(concept["charge"]["name"], "NETFLIX");
    assert_eq!(concept["count"], 4);
    assert_ne!(concept["transactionId"], json!(old.id));

    Ok(())
}
