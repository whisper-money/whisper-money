//! The transactions list, read side: the page (`TransactionController::index` and `categorize`),
//! its filters (`IndexTransactionRequest`, `Transaction::scopeApplyFilters`), the day totals and
//! filter summary, and the session API under `/api/transactions`. Ported from
//! `tests/Feature/TransactionFilterTest.php`, `Ai/CategorySourceFilterTest.php`,
//! `TransactionDayTotalsTest.php`, `TransactionFilterSummaryTest.php`, `ShowTransactionApiTest.php`
//! and `Api/TransactionDuplicateCheckTest.php`.

use app::enums::{CategorySource, CategoryType};
use app::models::{Account, Category, ExchangeRate, Label, Transaction, User};
use app::services::transaction_filters::TransactionFilters;
use laravel::http::client;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::{Date, date};
use serde_json::json;

async fn onboarded_user() -> laravel::Result<User> {
    User::factory().onboarded().create().await
}

/// A row of `user`'s on `account`, uncategorized, in the account's currency.
async fn row(
    user: &User,
    account: &Account,
    day: Date,
    amount: i64,
    description: &str,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: None,
        transaction_date: day,
        amount,
        currency_code: account.currency_code.clone(),
        description,
        notes: None,
    })
    .await
}

async fn ids_matching(filters: TransactionFilters) -> laravel::Result<Vec<laravel::str::Uuid>> {
    let mut ids = Transaction::query()
        .filter(filters.matching().await?)
        .pluck(Transaction::id)
        .await?;
    ids.sort();
    Ok(ids)
}

#[laravel::test]
async fn guests_are_sent_to_sign_up_from_the_transactions_page(app: Application) {
    app.get("/transactions")
        .await
        .assert_redirect_to("http://localhost/register");
}

#[laravel::test]
async fn the_page_lists_rows_newest_first_with_what_each_row_shows(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;
    let older = row(&user, &account, date(2026, 3, 1), -500, "Older").await?;
    let newer = create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: category.id,
        category_source: CategorySource::Ai,
        transaction_date: date(2026, 3, 2),
        currency_code: "USD",
    })
    .await?;
    newer.attach_labels([label.id]).await?;
    Transaction::factory().create().await?;

    app.get("/transactions")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("transactions/index")
        .has_count("transactions.data", 2)
        .equals("transactions.data.0.id", newer.id.to_string())
        .equals("transactions.data.0.ai_categorized", true)
        .equals("transactions.data.0.categorized_by_rule", json!(null))
        .has("transactions.data.0.account.bank")
        .equals("transactions.data.0.category.id", category.id.to_string())
        .has_count("transactions.data.0.labels", 1)
        .equals("transactions.data.1.id", older.id.to_string())
        .equals("transactions.data.1.ai_categorized", false)
        .missing("transactions.data.0.split_siblings")
        .equals("transactions.per_page", 50)
        .equals("transactions.next_cursor", json!(null))
        .equals("filterSummary", json!(null))
        .equals("appliedFilters.search", "")
        .equals("appliedFilters.category_ids", json!([]))
        .missing("appliedFilters.sort")
        .equals("dayTotals.2026-03-01", json!({ "count": 1, "total": -500 }))
        .has_count("accounts", 1)
        .has_count("labels", 1);

    Ok(())
}

#[laravel::test]
async fn the_cursor_pages_through_the_list_and_day_totals_count_every_matching_row(
    app: Application,
) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    row(&user, &account, date(2025, 11, 12), -100, "A").await?;
    for _ in 0..14 {
        row(&user, &account, date(2025, 11, 11), -1000, "B").await?;
    }

    let first = app
        .get("/transactions?per_page=10")
        .acting_as(&user)
        .await
        .assert_inertia();
    first
        .has_count("transactions.data", 10)
        .equals("dayTotals.2025-11-11", json!({ "count": 14, "total": -14000 }));
    let cursor = first
        .prop("transactions.next_cursor")
        .and_then(|cursor| cursor.as_str())
        .expect("a cursor");

    app.get(format!("/transactions?per_page=10&cursor={cursor}"))
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("transactions.data", 5)
        .equals("transactions.next_cursor", json!(null))
        .missing("dayTotals.2025-11-12");

    Ok(())
}

#[laravel::test]
async fn a_day_without_a_stored_rate_reads_it_from_the_currency_api(app: Application) -> laravel::Result<()> {
    let _http = client::fake().with("cdn.jsdelivr.net/*currencies/usd*", json!({ "usd": { "eur": 0.5 } }));
    let user = onboarded_user().await?;
    let dollars = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let euros = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    row(&user, &dollars, date(2026, 1, 5), -1000, "Here").await?;
    row(&user, &euros, date(2026, 1, 5), -1000, "Abroad").await?;
    row(&user, &dollars, date(2026, 1, 6), -1000, "Here").await?;
    row(&user, &euros, date(2026, 1, 6), -800, "Abroad").await?;
    create!(ExchangeRate {
        base_currency: "usd",
        date: date(2026, 1, 6),
        rates: json!({ "eur": 0.8 })
    })
    .await?;

    app.get("/transactions")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("dayTotals.2026-01-05", json!({ "count": 2, "total": -3000 }))
        .equals("dayTotals.2026-01-06", json!({ "count": 2, "total": -2000 }));

    Ok(())
}

#[laravel::test]
async fn a_day_whose_rate_no_source_has_has_no_total(app: Application) -> laravel::Result<()> {
    let _http = client::fake();
    let user = onboarded_user().await?;
    let dollars = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    let euros = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    row(&user, &dollars, date(2026, 1, 5), -1000, "Here").await?;
    row(&user, &euros, date(2026, 1, 5), -1000, "Abroad").await?;

    app.get("/transactions")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("dayTotals.2026-01-05", json!({ "count": 2, "total": null }));

    Ok(())
}

#[laravel::test]
async fn invalid_filters_are_refused(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;

    app.get("/transactions?date_from=01/06/2025")
        .acting_as(&user)
        .await
        .assert_invalid(&["date_from"]);
    app.get("/transactions?category_types[]=expense&category_types[]=bogus")
        .acting_as(&user)
        .await
        .assert_invalid(&["category_types.1"]);
    app.get("/api/transactions/summary?cashflow_block=fixed")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_unprocessable()
        .assert_invalid(&["date_from", "date_to"]);

    Ok(())
}

// Ported from `CategorySourceFilterTest.php`.
#[laravel::test]
async fn filters_transactions_to_only_ai_categorized_ones(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let ai = create!(Transaction::factory() { user_id: user.id, category_source: CategorySource::Ai }).await?;
    create!(Transaction::factory() { user_id: user.id, category_source: CategorySource::Manual }).await?;
    create!(Transaction::factory() { user_id: user.id, category_source: None }).await?;

    let ids = ids_matching(TransactionFilters {
        user_id: user.id,
        category_source: Some(CategorySource::Ai),
        ..TransactionFilters::default()
    })
    .await?;

    assert_eq!(ids, vec![ai.id]);

    Ok(())
}

/// Four rows around June 2025, and the ids of the two in it.
async fn rows_around_june(user: &User) -> laravel::Result<Vec<laravel::str::Uuid>> {
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let mut inside = Vec::new();
    for day in [date(2025, 5, 31), date(2025, 6, 1), date(2025, 6, 30), date(2025, 7, 1)] {
        let transaction = row(user, &account, day, -1, "Row").await?;
        if day.month() == 6 {
            inside.push(transaction.id);
        }
    }
    inside.sort();

    Ok(inside)
}

// Ported from `TransactionFilterTest.php`: saved filters and queued re-evaluations carry whatever
// was stored, so the scope can't rely on the request's validation.
#[laravel::test]
async fn date_range_keeps_the_whole_boundary_day_when_a_bound_carries_a_time(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let inside = rows_around_june(&user).await?;

    let within = ids_matching(TransactionFilters {
        user_id: user.id,
        date_from: Some("2025-06-01 18:30:00".to_owned()),
        date_to: Some("2025-06-30T09:15:00".to_owned()),
        ..TransactionFilters::default()
    })
    .await?;

    assert_eq!(within, inside);

    Ok(())
}

// Ported from `TransactionFilterTest.php`.
#[laravel::test]
async fn date_range_matches_nothing_for_an_unparseable_bound(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    rows_around_june(&user).await?;

    let unparseable = ids_matching(TransactionFilters {
        user_id: user.id,
        date_from: Some("not-a-date".to_owned()),
        ..TransactionFilters::default()
    })
    .await?;

    assert!(unparseable.is_empty());

    Ok(())
}

#[laravel::test]
async fn search_ignores_case_and_accents_across_texts(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let cafe = row(&user, &account, date(2026, 2, 1), -350, "CAFÉ Ñandú").await?;
    let mut noted = row(&user, &account, date(2026, 2, 2), -100, "Groceries").await?;
    update!(noted {
        notes: Some("café con leche".to_owned())
    })
    .await?;
    row(&user, &account, date(2026, 2, 3), -100, "Rent").await?;

    app.get("/transactions?search=cafe")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("transactions.data", 2)
        .equals("transactions.data.0.id", noted.id.to_string())
        .equals("transactions.data.1.id", cafe.id.to_string())
        .equals("appliedFilters.search", "cafe");
    // PHP's `empty('0')`: a search for "0" filters nothing.
    app.get("/transactions?search=0")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("transactions.data", 3);

    Ok(())
}

#[laravel::test]
async fn an_amount_filter_reads_major_units_at_each_currencys_scale(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let euros = create!(Account::factory() { user_id: user.id, currency_code: "EUR" }).await?;
    let yen = create!(Account::factory() { user_id: user.id, currency_code: "JPY" }).await?;
    let big_euros = row(&user, &euros, date(2026, 1, 1), 15_000, "150 EUR").await?;
    row(&user, &euros, date(2026, 1, 1), 5_000, "50 EUR").await?;
    let big_yen = row(&user, &yen, date(2026, 1, 1), 150, "150 JPY").await?;
    row(&user, &yen, date(2026, 1, 1), 50, "50 JPY").await?;

    let ids = ids_matching(TransactionFilters {
        user_id: user.id,
        amount_min: Some(100.0),
        ..TransactionFilters::default()
    })
    .await?;

    let mut expected = vec![big_euros.id, big_yen.id];
    expected.sort();
    assert_eq!(ids, expected);

    Ok(())
}

#[laravel::test]
async fn a_category_takes_its_children_and_labels_widen_the_same_filter(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let parent = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let child =
        create!(Category::factory() { user_id: user.id, parent_id: parent.id, r#type: CategoryType::Expense }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;
    let mut in_child = row(&user, &account, date(2026, 1, 1), -1, "Child").await?;
    update!(in_child {
        category_id: Some(child.id)
    })
    .await?;
    let labelled = row(&user, &account, date(2026, 1, 1), -1, "Labelled").await?;
    labelled.attach_labels([label.id]).await?;
    let uncategorized = row(&user, &account, date(2026, 1, 1), -1, "Nothing").await?;

    let by_parent_or_label = ids_matching(TransactionFilters {
        user_id: user.id,
        category_ids: vec![parent.id.to_string()],
        label_ids: vec![label.id],
        ..TransactionFilters::default()
    })
    .await?;
    let only_uncategorized = TransactionFilters {
        user_id: user.id,
        category_ids: vec!["uncategorized".to_owned()],
        ..TransactionFilters::default()
    };

    let mut expected = vec![in_child.id, labelled.id];
    expected.sort();
    assert_eq!(by_parent_or_label, expected);
    let mut uncategorized_ids = vec![uncategorized.id, labelled.id];
    uncategorized_ids.sort();
    assert_eq!(ids_matching(only_uncategorized).await?, uncategorized_ids);

    Ok(())
}

#[laravel::test]
async fn a_filtered_page_defers_the_summary_of_every_matching_row(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    row(&user, &account, date(2026, 5, 10), -300, "Lunch").await?;
    row(&user, &account, date(2026, 5, 20), -100, "Lunch").await?;
    row(&user, &account, date(2026, 4, 10), -200, "Lunch").await?;

    let page = app
        .get("/transactions?search=lunch&date_from=2026-05-01&date_to=2026-05-31")
        .acting_as(&user)
        .await
        .assert_inertia();
    page.missing("filterSummary");
    page.load_deferred_props()
        .await
        .equals("filterSummary.count", 2)
        .equals("filterSummary.total", -400)
        .equals("filterSummary.average", -200)
        .equals("filterSummary.kind", "expense")
        .equals("filterSummary.currency", "USD")
        .has_count("filterSummary.trend", 6)
        .equals("filterSummary.trend.5", json!({ "month": "2026-05", "total": -400 }))
        .equals("filterSummary.trend.4", json!({ "month": "2026-04", "total": -200 }))
        .equals("filterSummary.previous.date_from", "2026-04-01")
        .equals("filterSummary.previous.date_to", "2026-04-30")
        .equals("filterSummary.previous.months", 1)
        .equals("filterSummary.previous.days", 30)
        .equals("filterSummary.previous.total", -200);

    Ok(())
}

#[laravel::test]
async fn the_api_counts_and_sums_what_the_filters_match(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id, currency_code: "USD" }).await?;
    row(&user, &account, date(2026, 5, 10), -300, "Lunch").await?;
    row(&user, &account, date(2026, 5, 11), 1000, "Salary").await?;

    app.get("/api/transactions/count?search=lunch")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_path("count", 1);
    app.get("/api/transactions/summary")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_header("cache-control", "no-store, private")
        .assert_json_path("count", 2)
        .assert_json_path("kind", "mixed")
        .assert_json_path("previous", json!(null));

    Ok(())
}

#[laravel::test]
async fn one_row_is_served_to_its_owner_only(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let mine = row(&user, &account, date(2026, 1, 1), -100, "Mine").await?;
    let someone_elses = Transaction::factory().create().await?;
    let mut deleted = row(&user, &account, date(2026, 1, 1), -100, "Gone").await?;
    update!(deleted {
        deleted_at: Some(laravel::now().timestamp())
    })
    .await?;

    app.get(format!("/api/transactions/{}", mine.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_header("cache-control", "no-store, private")
        .assert_json_path("data.id", mine.id.to_string())
        .assert_json_path("data.ai_categorized", false)
        .assert_json_path("data.account.id", account.id.to_string());
    app.get(format!("/api/transactions/{}", someone_elses.id))
        .acting_as(&user)
        .await
        .assert_forbidden();
    app.get(format!("/api/transactions/{}", deleted.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_api_pages_the_users_rows_of_an_account(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let other = create!(Account::factory() { user_id: user.id }).await?;
    let newer = row(&user, &account, date(2026, 1, 2), -100, "Newer").await?;
    row(&user, &account, date(2026, 1, 1), -100, "Older").await?;
    row(&user, &other, date(2026, 1, 1), -100, "Elsewhere").await?;

    app.get(format!("/api/transactions?account_id={}&per_page=1", account.id))
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_path("data.0.id", newer.id.to_string())
        .assert_json_path("per_page", 1);
    // PHP's `(int) 'abc'` is 0, raised to the minimum of one.
    app.get("/api/transactions?per_page=abc")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_json_count_at("data", 1)
        .assert_json_path("per_page", 1);

    Ok(())
}

#[laravel::test]
async fn duplicates_match_on_day_amount_and_loose_description_or_external_id(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let mut held = row(&user, &account, date(2026, 1, 15), 1234, "Coffee Shop").await?;
    update!(held {
        external_transaction_id: Some("tr-1".to_owned())
    })
    .await?;

    app.post("/api/transactions/check-duplicates")
        .acting_as(&user)
        .json(json!({
            "account_id": account.id,
            "transactions": [
                { "transaction_date": "2026-01-15", "amount": 1234, "description": "  coffee\u{a0}SHOP " },
                { "transaction_date": "2026-01-15", "amount": 1235, "description": "Coffee Shop" },
                { "transaction_date": "2026-03-01", "amount": 9, "description": "Renamed", "external_id": "tr-1" },
            ],
        }))
        .await
        .assert_ok()
        .assert_json_path("duplicates", json!([true, false, true]));
    app.post("/api/transactions/check-duplicates")
        .acting_as(&user)
        .json(json!({
            "account_id": Account::factory().create().await?.id,
            "transactions": [{ "transaction_date": "2026-01-15", "amount": 1, "description": "x" }],
        }))
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_categorize_page_lists_the_uncategorized_rows(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let pending = row(&user, &account, date(2026, 1, 1), -100, "Pending").await?;
    create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;

    app.get("/transactions/categorize")
        .acting_as(&user)
        .await
        .assert_inertia()
        .component("transactions/categorize")
        .has_count("transactions", 1)
        .equals("transactions.0.id", pending.id.to_string())
        .has("transactions.0.account.bank")
        .missing("transactions.0.account.real_estate_detail")
        .has_count("accounts", 1);

    Ok(())
}

#[laravel::test]
async fn serving_newer_rows_moves_the_last_visit_marker(app: Application) -> laravel::Result<()> {
    let user = onboarded_user().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let served = row(&user, &account, date(2026, 1, 1), -100, "New").await?;

    app.get("/transactions")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("lastVisitAt", json!(null));

    let user = User::find(user.id).await?.expect("the user");
    assert_eq!(user.transactions_last_visited_at, served.created_at);

    Ok(())
}
