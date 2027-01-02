//! The payments offered to add to a recurring charge by hand.

use app::enums::{AccountType, RecurringLinkSource};
use app::models::{Account, Space, Transaction, User};
use app::services::forecast::recurring::{self, RecurringCharge};
use app::services::forecast::recurring_links::{self, Concept};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const OLD: &str = "Pago en GOOGLE*YOUTUBEPREMIUM";
const NEW: &str = "Pago en Google YouTube";

struct World {
    user: User,
    space_id: Uuid,
    account: Account,
    charge: RecurringCharge,
}

/// It is 2 Jan 2027, and the account pays 29.99 a month, last on 3 December.
async fn world(app: &Application) -> laravel::Result<World> {
    app.travel_to("2027-01-02T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let user = User::find(user.id).await?.expect("the user");
    let account = account_of(&user, None).await?;
    for day in ["2026-09-02", "2026-10-02", "2026-11-02", "2026-12-03"] {
        pay(&account, day, -2999, OLD).await?;
    }
    let space_id = user.current_space_id.expect("a space");
    let charge = recurring::for_user(user.id, space_id, user.local_today())
        .await?
        .remove(0);

    Ok(World {
        user,
        space_id,
        account,
        charge,
    })
}

async fn account_of(user: &User, space_id: Option<Uuid>) -> laravel::Result<Account> {
    let space_id = space_id.or(user.current_space_id);
    create!(Account::factory() { user_id: user.id, space_id: space_id, r#type: AccountType::Checking, currency_code: "EUR" })
        .await
}

async fn pay(account: &Account, on: &str, amount: i64, description: &str) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        space_id: account.space_id,
        account_id: account.id,
        category_id: None::<Uuid>,
        description: description,
        transaction_date: on.parse::<Date>()?,
        amount,
        currency_code: "EUR",
    })
    .await
}

impl World {
    fn url(&self) -> String {
        format!("/forecast/recurring-charges/{}/link-candidates", self.charge.key)
    }

    async fn candidates(&self, app: &Application, search: &str) -> Value {
        app.get(format!("{}?search={search}", self.url()))
            .acting_as(&self.user)
            .await
            .assert_ok()
            .json()
    }
}

fn names(candidates: &Value) -> Vec<&str> {
    candidates["others"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|candidate| candidate["name"].as_str().expect("a name"))
        .collect()
}

#[laravel::test]
async fn the_reworded_payment_comes_first_and_the_rest_newest_first(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = pay(&world.account, "2027-01-02", -2999, NEW).await?;
    // As close, but paid since before the charge's last payment: another charge.
    pay(&world.account, "2026-12-02", -2999, "GIMNASIO").await?;
    pay(&world.account, "2027-01-02", -2999, "GIMNASIO").await?;
    pay(&world.account, "2026-12-31", -3524, "SUPERMERCADO").await?;

    let candidates = world.candidates(&app, "").await;

    assert_eq!(
        candidates["match"],
        json!({
            "id": reworded.id,
            "date": "2027-01-02",
            "name": NEW,
            "description": NEW,
            "sourceText": NEW,
            "chargeName": null,
            "amount": -2999,
            "currencyCode": "EUR",
            "count": 1,
            "reason": "same_amount",
        })
    );
    assert_eq!(names(&candidates), ["GIMNASIO", "SUPERMERCADO", "GIMNASIO"]);
    assert_eq!(candidates["others"][0]["count"], 2);

    Ok(())
}

#[laravel::test]
async fn only_a_close_amount_on_about_the_due_day_is_the_match(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    pay(&world.account, "2027-01-02", -3400, "DEMASIADO CARO").await?;
    pay(&world.account, "2026-12-15", -2999, "OTRO DIA").await?;
    assert_eq!(world.candidates(&app, "").await["match"], json!(null));

    pay(&world.account, "2027-01-01", -3199, NEW).await?;
    let candidates = world.candidates(&app, "").await;
    assert_eq!(candidates["match"]["name"], NEW);
    assert_eq!(candidates["match"]["reason"], "similar_amount");

    Ok(())
}

#[laravel::test]
async fn what_cannot_be_added_is_left_out(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let space = create!(Space::factory() { owner_id: world.user.id }).await?;
    pay(&world.account, "2027-01-02", 2999, "GOOGLE REFUND").await?;
    pay(&world.account, "2027-01-02", -2999, "00012345").await?;
    for account in [
        account_of(&world.user, None).await?,
        account_of(&world.user, Some(space.id)).await?,
    ] {
        pay(&account, "2027-01-02", -2999, "OTRA CUENTA").await?;
    }
    let linked = pay(&world.account, "2027-01-02", -2999, NEW).await?;
    let (charge, concept) = (world.charge.concept().unwrap(), Concept::of(&linked).unwrap());
    assert!(
        recurring_links::link(
            &world.user,
            world.space_id,
            &charge,
            &concept,
            RecurringLinkSource::User
        )
        .await?
    );

    assert_eq!(world.candidates(&app, "").await, json!({ "match": null, "others": [] }));

    let stranger = User::find(User::factory().onboarded().create().await?.id)
        .await?
        .unwrap();
    app.get(world.url()).acting_as(&stranger).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn a_concept_others_are_linked_to_counts_theirs_too(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let mut concepts = Vec::new();
    for (name, months) in [("MUSICA", ["08", "09", "10"]), ("MUSICA NUEVA", ["11", "12", "12"])] {
        for (index, month) in months.iter().enumerate() {
            let day = if index == 2 && *month == "12" { 30 } else { 5 };
            let paid = pay(&world.account, &format!("2026-{month}-{day:02}"), -999, name).await?;
            concepts.push(Concept::of(&paid).unwrap());
        }
    }
    assert!(
        recurring_links::link(
            &world.user,
            world.space_id,
            &concepts[0],
            &concepts[3],
            RecurringLinkSource::User
        )
        .await?
    );

    let others = world.candidates(&app, "").await["others"].clone();
    let count_of = |name: &str| {
        let others = others.as_array().unwrap();
        others.iter().find(|candidate| candidate["name"] == name).unwrap()["count"].clone()
    };
    assert_eq!(count_of("MUSICA"), 6);
    assert_eq!(count_of("MUSICA NUEVA"), 3);

    Ok(())
}

#[laravel::test]
async fn a_search_reaches_payments_past_the_listed_ones(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    pay(&world.account, "2026-05-10", -1500, "Librería Cervantes").await?;
    pay(&world.account, "2026-06-10", -1700, "Librería Cervantes").await?;
    for day in 1..=31 {
        pay(&world.account, &format!("2026-12-{day:02}"), -250, "CAFETERIA").await?;
    }
    pay(&world.account, "2027-01-02", -2999, NEW).await?;

    let listed = world.candidates(&app, "").await;
    assert_eq!(names(&listed), vec!["CAFETERIA"; 30]);
    assert_eq!(listed["others"][0]["count"], 31);

    let found = world.candidates(&app, "libreria").await;
    assert_eq!(found["match"], json!(null));
    assert_eq!(names(&found), ["Librería Cervantes", "Librería Cervantes"]);
    assert_eq!(found["others"][0]["count"], 2);

    for month in ["09", "10", "11", "12"] {
        pay(&world.account, &format!("2026-{month}-20"), -4500, "GIMNASIO").await?;
    }
    recurring::forget(world.user.id, world.space_id).await?;
    let gym = &world.candidates(&app, "gimnasio").await["others"][0];
    assert_eq!(gym["chargeName"], "GIMNASIO");

    Ok(())
}
