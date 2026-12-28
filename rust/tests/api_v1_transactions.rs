//! `/api/v1/transactions`: what the PHP suite (`tests/Feature/Api/V1/TransactionsTest.php`) can't
//! check against this app, such as the job a write queues, and the filters' edges.

use crate::support::QueryLog;
use app::jobs::ReassignTransactionsToBudgets;
use app::models::{Account, Label, PersonalAccessToken, Transaction, User};
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use serde_json::json;

async fn writer(user: &User) -> laravel::Result<String> {
    let abilities = vec!["api:read".to_owned(), "api:write".to_owned()];
    let (_, plain) = PersonalAccessToken::issue(user, "api", abilities, None).await?;

    Ok(format!("Bearer {plain}"))
}

/// Port of `labels > it replaces the labels of an imported transaction and reassigns its budgets
/// silently`, whose assertion reads the PHP job object.
#[laravel::test]
async fn replaces_the_labels_of_an_imported_transaction_and_reassigns_its_budgets_silently(
    app: Application,
) -> laravel::Result<()> {
    let queue = queue::fake();
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory().imported() { user_id: user.id, account_id: account.id }).await?;
    let kept = create!(Label::factory() { user_id: user.id }).await?;
    let dropped = create!(Label::factory() { user_id: user.id }).await?;
    let added = create!(Label::factory() { user_id: user.id }).await?;
    transaction.attach_labels([kept.id, dropped.id]).await?;

    app.put(format!("/api/v1/transactions/{}/labels", transaction.id))
        .header("authorization", &writer(&user).await?)
        .json(json!({ "label_ids": [kept.id, added.id] }))
        .await
        .assert_ok()
        .assert_json_path("data.id", json!(transaction.id))
        .assert_json_count_at("data.labels", 2);

    let mut carried = transaction.label_ids().await?;
    carried.sort();
    let mut expected = vec![kept.id, added.id];
    expected.sort();
    assert_eq!(carried, expected);
    queue.assert_pushed_where::<ReassignTransactionsToBudgets>(|job| {
        job.transaction_ids == vec![transaction.id] && !job.notify
    });

    Ok(())
}

#[laravel::test]
async fn an_archived_label_is_refused_unless_the_transaction_carries_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
    let carried =
        create!(Label::factory() { user_id: user.id, name: "Carried", archived_at: Some(laravel::now().timestamp()) })
            .await?;
    let other =
        create!(Label::factory() { user_id: user.id, name: "Old", archived_at: Some(laravel::now().timestamp()) })
            .await?;
    transaction.attach_labels([carried.id]).await?;
    let bearer = writer(&user).await?;
    let path = format!("/api/v1/transactions/{}/labels", transaction.id);

    app.put(&path)
        .header("authorization", &bearer)
        .json(json!({ "label_ids": [carried.id] }))
        .await
        .assert_ok();
    app.put(&path)
        .header("authorization", &bearer)
        .json(json!({ "label_ids": [carried.id, other.id] }))
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.label_ids.0",
            json!("The label “Old” is archived, so it cannot be added. Unarchive it first to use it again."),
        );
    assert_eq!(transaction.label_ids().await?, vec![carried.id]);

    Ok(())
}

#[laravel::test]
async fn a_label_sent_twice_is_refused_as_a_duplicate_in_any_case(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;
    let upper = label.id.to_string().to_uppercase();

    let response = app
        .put(format!("/api/v1/transactions/{}/labels", transaction.id))
        .header("authorization", &writer(&user).await?)
        .json(json!({ "label_ids": [label.id, upper] }))
        .await;

    response.assert_status(422);
    assert_eq!(
        response.json()["errors"],
        json!({
            "label_ids.0": ["The label_ids.0 field has a duplicate value."],
            "label_ids.1": ["The label_ids.1 field has a duplicate value."],
        })
    );

    Ok(())
}

#[laravel::test]
async fn the_filters_narrow_the_list_by_text_amount_and_day(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let coffee = create!(Transaction::factory() {
        user_id: user.id, account_id: account.id, description: "Morning coffee", amount: -350_i64,
        transaction_date: date(2026, 1, 5),
    })
    .await?;
    create!(Transaction::factory() {
        user_id: user.id, account_id: account.id, description: "Rent", amount: -90_000_i64,
        transaction_date: date(2026, 1, 1),
    })
    .await?;
    let bearer = writer(&user).await?;

    app.get("/api/v1/transactions?query=COFFEE&min_amount=-1000&from=2026-1-2&to=2026-01-31")
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_path("data.0.id", json!(coffee.id));

    Ok(())
}

#[laravel::test]
async fn an_imported_transaction_moves_its_day_and_is_renamed_but_keeps_what_came_from_the_bank(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory().imported() {
        user_id: user.id, account_id: account.id, amount: -1_200_i64, transaction_date: date(2026, 1, 5),
    })
    .await?;
    let bearer = writer(&user).await?;
    let path = format!("/api/v1/transactions/{}", transaction.id);

    app.patch(&path)
        .header("authorization", &bearer)
        .json(json!({ "amount": -1, "description": "Changed", "transaction_date": "2026-01-07" }))
        .await
        .assert_status(422)
        .assert_json_path("errors.amount.0", json!("Only manually-created transactions can change amount. This one came from a bank or import, so those fields are locked; transaction_date, description, notes and category_id can still be edited here."));

    app.patch(&path)
        .header("authorization", &bearer)
        .json(json!({ "transaction_date": "2026-01-07", "description": "Groceries", "notes": "   " }))
        .await
        .assert_ok()
        .assert_json_path("data.transaction_date", json!("2026-01-07"))
        .assert_json_path("data.description", json!("Groceries"))
        .assert_json_path("data.source_description", json!(transaction.description))
        .assert_json_path("data.amount", json!(-1_200))
        .assert_json_path("data.notes", json!(null))
        .assert_json_path("balance_updated", json!(false));

    Ok(())
}

#[laravel::test]
async fn a_time_of_day_changes_the_date_even_within_its_day(app: Application) -> laravel::Result<()> {
    let start: laravel::time::Timestamp = "2026-01-10T09:00:00Z".parse()?;
    app.travel_to(start);
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory() {
        user_id: user.id, account_id: account.id, amount: -1_200_i64, transaction_date: date(2026, 1, 5),
    })
    .await?;
    let bearer = writer(&user).await?;
    let path = format!("/api/v1/transactions/{}", transaction.id);

    for (hour, (sent, moved)) in [
        ("2026-01-05", false),
        ("2026-01-05 00:00:00", false),
        ("2026-01-05 10:00", true),
    ]
    .into_iter()
    .enumerate()
    {
        app.travel_to(start + laravel::time::SignedDuration::from_hours(i64::try_from(hour)? + 1));
        app.patch(&path)
            .header("authorization", &bearer)
            .json(json!({ "transaction_date": sent, "update_balance": true }))
            .await
            .assert_ok()
            .assert_json_path("data.transaction_date", json!("2026-01-05"))
            .assert_json_path("balance_updated", json!(moved));
        let touched = Transaction::find_or_fail(transaction.id).await?.updated_at != Some(start);
        assert_eq!(touched, moved, "{sent}");
    }

    Ok(())
}

#[laravel::test]
async fn a_label_on_two_parts_of_a_split_is_a_duplicate(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction =
        create!(Transaction::factory() { user_id: user.id, account_id: account.id, amount: -5_000_i64 }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;

    let response = app
        .post(format!("/api/v1/transactions/{}/split", transaction.id))
        .header("authorization", &writer(&user).await?)
        .json(json!({ "splits": [
            { "amount": -3_000, "label_ids": [label.id] },
            { "amount": -2_000, "label_ids": [label.id.to_string().to_uppercase()] },
        ] }))
        .await;

    response.assert_status(422);
    assert_eq!(
        response.json()["errors"],
        json!({
            "splits.0.label_ids.0": ["The splits.0.label_ids.0 field has a duplicate value."],
            "splits.1.label_ids.0": ["The splits.1.label_ids.0 field has a duplicate value."],
        })
    );

    Ok(())
}

#[laravel::test]
async fn a_split_merged_back_answers_with_the_original_and_its_category(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let category = create!(app::models::Category::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory() {
        user_id: user.id, account_id: account.id, amount: -5_000_i64, category_id: Some(category.id),
    })
    .await?;
    let bearer = writer(&user).await?;

    let split = app
        .post(format!("/api/v1/transactions/{}/split", transaction.id))
        .header("authorization", &bearer)
        .json(json!({ "splits": [{ "amount": -3_000 }, { "amount": -2_000, "category_id": category.id }] }))
        .await;
    split
        .assert_status(201)
        .assert_json_count_at("data", 2)
        .assert_json_path("data.0.split_parent_id", json!(transaction.id))
        .assert_json_path("data.0.category", json!(null))
        .assert_json_path("data.1.category.id", json!(category.id));
    let part = split.json()["data"][1]["id"].as_str().unwrap_or_default().to_owned();

    app.post(format!("/api/v1/transactions/{part}/merge-splits"))
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_path("data.id", json!(transaction.id))
        .assert_json_path("data.amount", json!(-5_000))
        .assert_json_path("data.category.id", json!(category.id));

    Ok(())
}

#[laravel::test]
async fn a_transaction_on_a_connected_account_moves_no_balance_and_refuses_an_archived_label(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory().connected() { user_id: user.id }).await?;
    let archived =
        create!(Label::factory() { user_id: user.id, name: "Old", archived_at: Some(laravel::now().timestamp()) })
            .await?;
    let bearer = writer(&user).await?;
    let fields = json!({
        "account_id": account.id, "description": "Lunch", "amount": -1_250, "transaction_date": "2026-01-05",
        "update_balance": true,
    });

    let mut with_label = fields.clone();
    with_label["label_ids"] = json!([archived.id]);
    app.post("/api/v1/transactions")
        .header("authorization", &bearer)
        .json(with_label)
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.label_ids.0",
            json!("The label “Old” is archived, so it cannot be added. Unarchive it first to use it again."),
        );

    app.post("/api/v1/transactions")
        .header("authorization", &bearer)
        .json(fields)
        .await
        .assert_status(201)
        .assert_json_path("data.currency", json!(account.currency_code))
        .assert_json_path("data.source", json!("manually_created"))
        .assert_json_path("balance_updated", json!(false));

    Ok(())
}

/// A date is what PHP's parser reads: a phrase naming a day passes, a relative one alone doesn't.
#[laravel::test]
async fn a_date_phrase_naming_a_day_is_read_and_a_relative_one_refused(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-19T15:42:07Z".parse::<laravel::time::Timestamp>()?);
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let transaction = create!(Transaction::factory() {
        user_id: user.id, account_id: account.id, transaction_date: date(2026, 1, 5),
    })
    .await?;
    let bearer = writer(&user).await?;
    let path = format!("/api/v1/transactions/{}", transaction.id);

    for (sent, day) in [
        ("10 September 2026", "2026-09-10"),
        ("2026-01-31 +1 month", "2026-03-03"),
        ("last day of february 2028", "2028-02-29"),
        ("2026-03-04T23:30:00-05:00", "2026-03-04"),
    ] {
        app.patch(&path)
            .header("authorization", &bearer)
            .json(json!({ "transaction_date": sent }))
            .await
            .assert_ok()
            .assert_json_path("data.transaction_date", json!(day));
    }

    for sent in ["tomorrow", "+1 week", "last day of next month", "next monday"] {
        app.patch(&path)
            .header("authorization", &bearer)
            .json(json!({ "transaction_date": sent }))
            .await
            .assert_status(422)
            .assert_json_path(
                "errors.transaction_date.0",
                json!("The transaction date field must be a valid date."),
            );
    }

    app.get("/api/v1/transactions?from=first%20day%20of%20march%202026&to=2026-03-05%20-1%20day")
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1);

    Ok(())
}

/// A new transaction's date goes to MySQL as sent, as PHP's does: the row holds what MySQL reads,
/// the answer what Eloquent's cast reads (a number is a Unix timestamp to it), and a date MySQL
/// can't read fails the write.
#[laravel::test]
async fn a_new_transaction_stores_its_date_as_mysql_reads_it(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let bearer = writer(&user).await?;
    let create = |sent: &str| {
        app.post("/api/v1/transactions")
            .header("authorization", &bearer)
            .json(json!({
                "account_id": account.id, "description": "Coffee", "amount": -350, "transaction_date": sent,
            }))
    };

    let response = create("20260304").await;
    response
        .assert_created()
        .assert_json_path("data.transaction_date", json!("1970-08-23"));
    let id: laravel::str::Uuid = response.json()["data"]["id"].as_str().unwrap().parse()?;
    assert_eq!(Transaction::find_or_fail(id).await?.transaction_date, date(2026, 3, 4));

    create("2026-3-4 10:00")
        .await
        .assert_created()
        .assert_json_path("data.transaction_date", json!("2026-03-04"));
    create("March 4, 2026").await.assert_status(500);

    Ok(())
}

#[laravel::test]
async fn labels_are_checked_in_one_query_each_however_many_are_sent(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let mut labels = Vec::new();
    for _ in 0..30 {
        labels.push(create!(Label::factory() { user_id: user.id }).await?.id);
    }
    let bearer = writer(&user).await?;
    let queries = QueryLog::start();

    for sent in [&labels[..], &labels[..1]] {
        let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
        queries.take();
        app.put(format!("/api/v1/transactions/{}/labels", transaction.id))
            .header("authorization", &bearer)
            .json(json!({ "label_ids": sent }))
            .await
            .assert_ok();

        let lookups: Vec<String> = queries
            .take()
            .into_iter()
            .filter(|sql| sql.contains("from `labels` where"))
            .collect();
        assert_eq!(lookups.len(), 2, "{} labels: {lookups:#?}", sent.len());
    }

    Ok(())
}
