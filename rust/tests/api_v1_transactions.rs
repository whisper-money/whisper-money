//! `/api/v1/transactions`: what the PHP suite (`tests/Feature/Api/V1/TransactionsTest.php`) can't
//! check against this app, such as the job a write queues, and the filters' edges.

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

    app.put(&format!("/api/v1/transactions/{}/labels", transaction.id))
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
        .put(&format!("/api/v1/transactions/{}/labels", transaction.id))
        .header("authorization", &writer(&user).await?)
        .json(json!({ "label_ids": [label.id, upper] }))
        .await;

    response.assert_status(422);
    assert_eq!(
        response.json()["errors"],
        json!({
            "label_ids.0": ["The label ids.0 field has a duplicate value."],
            "label_ids.1": ["The label ids.1 field has a duplicate value."],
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
