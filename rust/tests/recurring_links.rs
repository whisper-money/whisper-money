//! Linking what the bank now calls a payment to the recurring charge it was.

use app::enums::{
    AccountType, RecurringChargeKind, RecurringChargeKindSource, RecurringLinkSource, RecurringLinkStatus,
};
use app::models::{Account, ForecastRecurringKind, ForecastRecurringLink, Space, Transaction, User};
use app::services::forecast::recurring::{self, RecurringCharge};
use app::services::forecast::recurring_links::{self, Concept};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

pub const OLD: &str = "Pago en GOOGLE*YOUTUBEPREMIUM";
pub const NEW: &str = "Pago en Google YouTube";

pub struct World {
    pub user: User,
    pub space_id: Uuid,
    pub account: Account,
}

/// It is 2 Jan 2027 for a user with a checking account.
pub async fn world(app: &Application) -> laravel::Result<World> {
    app.travel_to("2027-01-02T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let user = User::find(user.id).await?.expect("the user");
    let account = account_of(&user).await?;

    Ok(World {
        space_id: user.current_space_id.expect("a space"),
        user,
        account,
    })
}

pub async fn account_of(user: &User) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await
}

pub async fn pay(account: &Account, on: &str, amount: i64, description: &str) -> laravel::Result<Transaction> {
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

/// The charge as the bank called it until December, and its first payment under the new name.
pub async fn reworded_youtube(world: &World) -> laravel::Result<Transaction> {
    for day in ["2026-09-02", "2026-10-02", "2026-11-02", "2026-12-03"] {
        pay(&world.account, day, -2999, OLD).await?;
    }

    pay(&world.account, "2027-01-02", -2999, NEW).await
}

/// The concept paid on the 2nd of each month.
pub async fn monthly(world: &World, months: &[&str], description: &str) -> laravel::Result<Concept> {
    let mut last = None;
    for month in months {
        last = Some(pay(&world.account, &format!("{month}-02"), -2999, description).await?);
    }

    Ok(Concept::of(&last.expect("a month")).expect("a concept"))
}

impl World {
    pub async fn charges(&self) -> laravel::Result<Vec<RecurringCharge>> {
        recurring::for_user(self.user.id, self.space_id, self.user.local_today()).await
    }

    /// The user's only charge.
    pub async fn charge(&self) -> laravel::Result<RecurringCharge> {
        let mut charges = self.charges().await?;
        assert_eq!(charges.len(), 1, "{charges:?}");

        Ok(charges.remove(0))
    }

    pub async fn links(&self) -> laravel::Result<Vec<ForecastRecurringLink>> {
        ForecastRecurringLink::query()
            .filter(ForecastRecurringLink::user_id.eq(self.user.id))
            .order_by(ForecastRecurringLink::id)
            .get()
            .await
    }

    pub async fn link(&self, app: &Application, key: &str, transaction: &Transaction) -> TestResponse {
        app.post("/forecast/recurring-charges/links")
            .acting_as(&self.user)
            .json(json!({ "key": key, "transaction_id": transaction.id }))
            .await
    }

    pub async fn unlink(&self, app: &Application, link: &ForecastRecurringLink) -> TestResponse {
        app.delete(format!("/forecast/recurring-charges/links/{}", link.id))
            .acting_as(&self.user)
            .await
    }

    pub async fn panel(&self) -> laravel::Result<Value> {
        recurring::present(&self.user, self.space_id).await
    }

    async fn join(&self, charge: &Concept, concept: &Concept, source: RecurringLinkSource) -> laravel::Result<bool> {
        recurring_links::link(&self.user, self.space_id, charge, concept, source).await
    }
}

#[laravel::test]
async fn a_reworded_charge_goes_on_as_one_once_linked(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    let before = world.charge().await?;
    create!(ForecastRecurringKind {
        user_id: world.user.id,
        space_id: Some(world.space_id),
        charge_key: before.key.clone(),
        kind: Some(RecurringChargeKind::Subscription),
        source: RecurringChargeKindSource::User,
    })
    .await?;
    app.post("/forecast/recurring-charges/views")
        .acting_as(&world.user)
        .json(json!({ "keys": [before.key] }))
        .await
        .assert_redirect();
    // Kept from before the link, which has to forget it.
    assert_eq!(world.panel().await?["charges"][0]["lastChargedOn"], "2026-12-03");

    world.link(&app, &before.key, &reworded).await.assert_redirect();

    let panel = world.panel().await?;
    assert_eq!(panel["charges"].as_array().map(Vec::len), Some(1));
    let charge = &panel["charges"][0];
    assert_eq!(charge["key"], before.key.as_str());
    assert_eq!(charge["name"], OLD);
    assert_eq!(charge["kind"], "subscription");
    assert_eq!(charge["isNew"], false);
    assert_eq!(charge["nextChargeOn"], "2027-02-02");

    let link = world.links().await?.remove(0);
    let detail = app
        .get(format!("/forecast/recurring-charges/{}", before.key))
        .acting_as(&world.user)
        .await
        .assert_ok()
        .json();
    assert_eq!(
        detail["concepts"],
        json!([
            { "id": null, "name": OLD, "firstDate": "2026-09-02", "lastDate": "2026-12-03", "count": 4, "source": null },
            { "id": link.id, "name": NEW, "firstDate": "2027-01-02", "lastDate": "2027-01-02", "count": 1, "source": "user" },
        ])
    );
    assert_eq!(detail["canLinkConcepts"], true);
    assert_eq!(detail["transactions"][0]["linkId"], json!(link.id));
    assert_eq!(detail["transactions"][1]["linkId"], json!(null));

    // The next payment under the new name joins on its own.
    app.travel_to("2027-02-03T12:00:00Z".parse::<Timestamp>()?);
    pay(&world.account, "2027-02-02", -2999, NEW).await?;
    let later = world.charge().await?;
    assert_eq!(later.key, before.key);
    assert_eq!(later.name, OLD);
    assert_eq!(later.transaction_ids.len(), 6);
    assert_eq!(later.next_charge_on, "2027-03-02".parse::<Date>()?);

    // Unlinking now leaves nothing in the list, and can still be undone.
    world.unlink(&app, &link).await.assert_redirect();
    assert!(world.charges().await?.is_empty());
    world.link(&app, &before.key, &reworded).await.assert_redirect();
    assert_eq!(world.charge().await?.transaction_ids.len(), 6);

    Ok(())
}

#[laravel::test]
async fn an_unlinked_concept_is_only_linked_again_by_hand(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    let before = world.charge().await?;
    let (charge, concept) = (before.concept().unwrap(), Concept::of(&reworded).unwrap());
    assert!(world.join(&charge, &concept, RecurringLinkSource::Auto).await?);
    assert_eq!(world.links().await?[0].source, RecurringLinkSource::Auto);
    world.panel().await?;

    world.unlink(&app, &world.links().await?[0]).await.assert_redirect();

    assert_eq!(world.panel().await?["charges"][0]["lastChargedOn"], "2026-12-03");
    assert_eq!(world.links().await?[0].status, RecurringLinkStatus::Rejected);
    assert!(!world.join(&charge, &concept, RecurringLinkSource::Auto).await?);

    for _ in 0..2 {
        world.link(&app, &before.key, &reworded).await.assert_redirect();
    }

    let links = world.links().await?;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].status, RecurringLinkStatus::Linked);
    assert_eq!(links[0].source, RecurringLinkSource::User);
    assert_eq!(world.charge().await?.transaction_ids.len(), 5);

    // A refused proposal counts the same as an undone link.
    recurring_links::reject(world.user.id, world.space_id, &charge, &concept).await?;
    assert!(!world.join(&charge, &concept, RecurringLinkSource::Auto).await?);
    assert_eq!(world.charge().await?.transaction_ids.len(), 4);

    Ok(())
}

#[laravel::test]
async fn links_resolve_to_the_first_charge_and_never_make_a_cycle(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let a = monthly(&world, &["2026-01", "2026-02", "2026-03", "2026-04"], "ALFA VIDEO").await?;
    let b = monthly(&world, &["2026-05", "2026-06", "2026-07", "2026-08"], "BRAVO VIDEO").await?;
    let c = monthly(&world, &["2026-09", "2026-10", "2026-11", "2026-12"], "CHARLIE VIDEO").await?;
    let by_hand = RecurringLinkSource::User;
    assert_eq!(world.charge().await?.key, c.key());

    assert!(world.join(&b, &c, by_hand).await?);
    assert_eq!(world.charge().await?.key, b.key());
    assert!(world.join(&a, &b, by_hand).await?);
    let all = world.charge().await?;
    assert_eq!((all.key.as_str(), all.transaction_ids.len()), (a.key().as_str(), 12));
    assert_eq!(all.name, "ALFA VIDEO");

    // The other way round it is already the same charge.
    assert!(world.join(&c, &a, by_hand).await?);
    assert!(world.join(&b, &a, by_hand).await?);
    assert_eq!(world.links().await?.len(), 2);

    // A concept linked to a linked one goes to the root, as from a page that still shows that one.
    let d = pay(&world.account, "2027-01-02", -2999, "DELTA VIDEO").await?;
    world.link(&app, &c.key(), &d).await.assert_redirect();
    let links = world.links().await?;
    assert_eq!(links[2].charge_key, a.key());
    assert_eq!(world.charge().await?.transaction_ids.len(), 13);

    // Undoing a link gives back the charge with what had been linked to it.
    let to_a = links.iter().find(|link| link.concept_key == b.key()).unwrap();
    world.unlink(&app, to_a).await.assert_redirect();
    let charges = world.charges().await?;
    let back = charges.iter().find(|charge| charge.key == b.key()).expect("the charge");
    assert_eq!(back.transaction_ids.len(), 8);

    Ok(())
}

#[laravel::test]
async fn a_concept_linked_by_hand_to_another_charge_leaves_the_one_it_was_in(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let months = ["2026-09", "2026-10", "2026-11", "2026-12"];
    let music = monthly(&world, &months, "MUSICA").await?;
    let video = monthly(&world, &months, "VIDEO").await?;
    let new = Concept::of(&pay(&world.account, "2027-01-02", -2999, NEW).await?).unwrap();

    assert!(world.join(&music, &new, RecurringLinkSource::User).await?);
    assert!(!world.join(&video, &new, RecurringLinkSource::Auto).await?);
    assert!(world.join(&video, &new, RecurringLinkSource::User).await?);

    let charges = world.charges().await?;
    let paid = |concept: &Concept| {
        let charge = charges.iter().find(|charge| charge.key == concept.key()).unwrap();
        charge.transaction_ids.len()
    };
    assert_eq!((paid(&music), paid(&video)), (4, 5));
    assert_eq!(world.links().await?[0].status, RecurringLinkStatus::Rejected);

    Ok(())
}

#[laravel::test]
async fn an_automatic_link_respects_a_rejection_through_other_links(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let a = monthly(&world, &["2026-01", "2026-02", "2026-03", "2026-04"], "ALFA VIDEO").await?;
    let b = monthly(&world, &["2026-05", "2026-06", "2026-07", "2026-08"], "BRAVO VIDEO").await?;
    let c = monthly(&world, &["2026-09", "2026-10", "2026-11", "2026-12"], "CHARLIE VIDEO").await?;
    assert!(world.join(&b, &c, RecurringLinkSource::User).await?);
    assert!(world.join(&a, &b, RecurringLinkSource::User).await?);

    let to_b = world.links().await?.remove(0);
    world.unlink(&app, &to_b).await.assert_redirect();

    assert!(!world.join(&a, &c, RecurringLinkSource::Auto).await?);
    assert!(!world.join(&c, &a, RecurringLinkSource::Auto).await?);

    Ok(())
}

#[laravel::test]
async fn a_linked_concept_that_stops_repeating_does_not_take_the_charge_out_of_the_list(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    let before = world.charge().await?;
    world.link(&app, &before.key, &reworded).await.assert_redirect();

    app.travel_to("2027-01-08T12:00:00Z".parse::<Timestamp>()?);
    for day in ["2027-01-04", "2027-01-05", "2027-01-07"] {
        pay(&world.account, day, -1200, NEW).await?;
    }
    recurring::forget(world.user.id, world.space_id).await?;

    let charge = world.charge().await?;
    assert_eq!((&charge.key, charge.transaction_ids.len()), (&before.key, 4));
    let detail = recurring::history_of(&world.user, world.space_id, &charge).await?;
    assert_eq!(detail["concepts"][1]["id"], json!(world.links().await?[0].id));

    Ok(())
}

#[laravel::test]
async fn what_cannot_be_linked_is_refused_and_leaves_nothing_behind(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    reworded_youtube(&world).await?;
    let key = world.charge().await?.key;
    let refund = pay(&world.account, "2026-12-20", 2999, "GOOGLE REFUND").await?;
    let wordless = pay(&world.account, "2026-12-20", -2999, "00012345").await?;
    let mut coffee = pay(&world.account, "2026-12-01", -250, "CAFETERIA").await?;
    for day in 2..=20 {
        coffee = pay(&world.account, &format!("2026-12-{day:02}"), -250, "CAFETERIA").await?;
    }

    for transaction in [&refund, &wordless, &coffee] {
        world
            .link(&app, &key, transaction)
            .await
            .assert_invalid(&["transaction_id"]);
    }

    for day in ["2026-10-15", "2026-11-15", "2026-12-15"] {
        pay(&world.account, day, -4500, "00012345").await?;
    }
    recurring::forget(world.user.id, world.space_id).await?;
    let charges = world.charges().await?;
    let clustered = charges.iter().find(|charge| charge.fingerprint.is_none()).unwrap();
    world.link(&app, &clustered.key, &coffee).await.assert_invalid(&["key"]);
    let detail = recurring::history_of(&world.user, world.space_id, clustered).await?;
    assert_eq!(detail["canLinkConcepts"], false);
    assert_eq!(detail["concepts"].as_array().map(Vec::len), Some(1));

    assert!(world.links().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn ids_outside_the_users_space_and_the_charges_account_do_not_exist(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    let key = world.charge().await?.key;
    let space = create!(Space::factory() { owner_id: world.user.id }).await?;
    let elsewhere = create!(Account::factory() { user_id: world.user.id, space_id: Some(space.id) }).await?;
    let stranger = User::find(User::factory().onboarded().create().await?.id)
        .await?
        .unwrap();

    for account in [account_of(&stranger).await?, elsewhere, account_of(&world.user).await?] {
        let transaction = pay(&account, "2027-01-02", -2999, NEW).await?;
        world.link(&app, &key, &transaction).await.assert_not_found();
    }
    app.post("/forecast/recurring-charges/links")
        .acting_as(&stranger)
        .json(json!({ "key": key, "transaction_id": reworded.id }))
        .await
        .assert_not_found();

    world.link(&app, &key, &reworded).await.assert_redirect();
    let mut link = world.links().await?.remove(0);
    app.delete(format!("/forecast/recurring-charges/links/{}", link.id))
        .acting_as(&stranger)
        .await
        .assert_not_found();
    update!(link {
        space_id: Some(space.id)
    })
    .await?;
    world.unlink(&app, &link).await.assert_not_found();
    assert_eq!(world.links().await?[0].status, RecurringLinkStatus::Linked);

    Ok(())
}

#[laravel::test]
async fn a_charge_keeps_its_key_and_name_once_its_own_payments_leave_the_history(
    app: Application,
) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    let before = world.charge().await?;
    world.link(&app, &before.key, &reworded).await.assert_redirect();

    app.travel_to("2029-06-03T12:00:00Z".parse::<Timestamp>()?);
    for month in ["2029-02", "2029-03", "2029-04", "2029-05", "2029-06"] {
        pay(&world.account, &format!("{month}-02"), -2999, NEW).await?;
    }

    let charge = world.charge().await?;
    assert_eq!((&charge.key, charge.name.as_str()), (&before.key, OLD));
    assert_eq!(charge.transaction_ids.len(), 5);
    let detail = recurring::history_of(&world.user, world.space_id, &charge).await?;
    assert_eq!(
        detail["concepts"][0],
        json!({ "id": null, "name": OLD, "firstDate": null, "lastDate": null, "count": 0, "source": null })
    );
    assert_eq!(detail["concepts"][1]["count"], 5);

    Ok(())
}

#[laravel::test]
async fn deleting_the_account_deletes_its_links(app: Application) -> laravel::Result<()> {
    let world = world(&app).await?;
    let reworded = reworded_youtube(&world).await?;
    let key = world.charge().await?.key;
    world.link(&app, &key, &reworded).await.assert_redirect();

    Account::query()
        .filter(Account::id.eq(world.account.id))
        .delete()
        .await?;

    assert!(world.links().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_charge_linked_late_keeps_the_kind_the_user_gave_it(app: Application) -> laravel::Result<()> {
    for (given, on_the_charge, kept) in [
        (RecurringChargeKind::Subscription, None, Some("subscription")),
        (
            RecurringChargeKind::Subscription,
            Some((RecurringChargeKind::Fixed, RecurringChargeKindSource::Ai)),
            Some("subscription"),
        ),
        (
            RecurringChargeKind::Subscription,
            Some((RecurringChargeKind::Fixed, RecurringChargeKindSource::User)),
            Some("fixed"),
        ),
        (RecurringChargeKind::NotRecurring, None, None),
    ] {
        let world = world(&app).await?;
        let old = monthly(&world, &["2026-06", "2026-07", "2026-08", "2026-09"], "ALFA VIDEO").await?;
        let new = monthly(&world, &["2026-10", "2026-11", "2026-12", "2027-01"], "BRAVO VIDEO").await?;
        let kinds = std::iter::once((&old, (given, RecurringChargeKindSource::User)))
            .chain(on_the_charge.map(|kind| (&new, kind)));
        for (concept, (kind, source)) in kinds {
            create!(ForecastRecurringKind {
                user_id: world.user.id,
                space_id: Some(world.space_id),
                charge_key: concept.key(),
                kind: Some(kind),
                source: source,
            })
            .await?;
        }
        // The old one left the list long ago.
        assert_eq!(world.charge().await?.key, new.key());
        let payment = Transaction::query()
            .filter(Transaction::account_id.eq(world.account.id) & Transaction::description.eq("ALFA VIDEO"))
            .first()
            .await?
            .expect("a payment");

        world.link(&app, &new.key(), &payment).await.assert_redirect();

        let charge = &world.panel().await?["charges"][0];
        assert_eq!(charge["transactionIds"].as_array().map(Vec::len), Some(8));
        assert_eq!(charge["kind"], json!(kept), "{given:?} over {on_the_charge:?}");
    }

    Ok(())
}
