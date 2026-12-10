//! `App\Services\CreditCards\CreditCardStatementService` and the accounts page's `creditCardUsage`,
//! ported from `tests/Feature/CreditCardStatementTest.php` and `CreditCardNoBalanceTest.php`.

use app::enums::{AccountType, CategoryType, StatementFrequency};
use app::models::{Account, Category, CreditCardDetail, ExchangeRate, Transaction, User};
use app::services::credit_cards::{CreditCardStatements, Figures};
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn d(day: &str) -> Date {
    day.parse().expect("a Y-m-d date")
}

/// The PHP test's `beforeEach`: a EUR card whose statement closes on the 5th and is charged on
/// the 20th, with an expense and a transfer category.
struct Card {
    user: User,
    card: Account,
    expense: Category,
    transfer: Category,
    detail: CreditCardDetail,
}

impl Card {
    async fn new() -> laravel::Result<Self> {
        let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
        let card = create!(Account::factory().credit_card() { user_id: user.id, currency_code: "EUR" }).await?;
        let expense = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
        let transfer = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Transfer }).await?;
        let detail = create!(CreditCardDetail::factory() {
            account_id: card.id,
            statement_closing_date: d("2026-03-05"),
            payment_due_date: d("2026-03-20"),
        })
        .await?;

        Ok(Self {
            user,
            card,
            expense,
            transfer,
            detail,
        })
    }

    async fn dates(&mut self, closing: &str, due: &str, frequency: StatementFrequency) -> laravel::Result<()> {
        let detail = &mut self.detail;
        update!(detail {
            statement_closing_date: d(closing),
            payment_due_date: d(due),
            statement_frequency: frequency,
        })
        .await?;

        Ok(())
    }

    async fn limit(&mut self, limit: i64) -> laravel::Result<()> {
        let detail = &mut self.detail;
        update!(detail { credit_limit: limit }).await?;

        Ok(())
    }

    async fn row(
        &self,
        amount: i64,
        day: &str,
        category: Option<Uuid>,
        booked: Option<&str>,
    ) -> laravel::Result<Transaction> {
        create!(Transaction::factory() {
            user_id: self.user.id,
            account_id: self.card.id,
            category_id: category,
            currency_code: "EUR",
            amount,
            transaction_date: d(day),
            source_date: booked.map(d),
        })
        .await
    }

    async fn purchase(&self, amount: i64, day: &str) -> laravel::Result<Transaction> {
        self.row(amount, day, Some(self.expense.id), None).await
    }

    async fn repayment(&self, amount: i64, day: &str) -> laravel::Result<Transaction> {
        self.row(amount, day, Some(self.transfer.id), None).await
    }

    async fn figures_on(&self, today: &str) -> laravel::Result<Figures> {
        let detail = CreditCardDetail::query()
            .filter(CreditCardDetail::account_id.eq(self.card.id))
            .first()
            .await?;

        CreditCardStatements::default()
            .figures_on(&self.card, detail.as_ref(), d(today))
            .await
    }

    async fn estimate_on(&self, today: &str) -> laravel::Result<Value> {
        Ok(serde_json::to_value(
            self.figures_on(today).await?.credit_card_statement,
        )?)
    }

    async fn usage_on(&self, today: &str) -> laravel::Result<Value> {
        Ok(serde_json::to_value(self.figures_on(today).await?.credit_card_usage)?)
    }
}

/// Pest's `toMatchArray`: every key of `expected` is in `actual` with that value.
#[track_caller]
fn assert_matches(actual: &Value, expected: Value) {
    for (key, value) in expected.as_object().expect("an object") {
        assert_eq!(&actual[key], value, "{key} in {actual}");
    }
}

// Amounts

#[laravel::test]
async fn it_adds_up_the_closed_statement_and_the_open_cycle_separately(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-1000, "2026-02-06").await?;
    card.purchase(-2000, "2026-03-05").await?;
    card.purchase(-4000, "2026-03-06").await?;
    card.purchase(-8000, "2026-02-05").await?;

    let estimate = card.estimate_on("2026-03-10").await?;

    assert_matches(
        &estimate["next_payment"],
        json!({"period_from": "2026-02-06", "closing_date": "2026-03-05", "due_date": "2026-03-20", "amount": 3000, "is_final": true}),
    );
    assert_matches(
        &estimate["current_cycle"],
        json!({"period_from": "2026-03-06", "closing_date": "2026-04-05", "due_date": "2026-04-20", "amount": 4000}),
    );

    Ok(())
}

#[laravel::test]
async fn it_charges_the_open_cycle_as_a_provisional_amount_once_the_due_date_has_passed(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-1000, "2026-03-01").await?;
    card.purchase(-2500, "2026-03-15").await?;

    assert_matches(
        &card.estimate_on("2026-03-21").await?["next_payment"],
        json!({"closing_date": "2026-04-05", "due_date": "2026-04-20", "amount": 2500, "is_final": false}),
    );

    Ok(())
}

#[laravel::test]
async fn it_adds_up_a_week_of_purchases_on_a_weekly_card(_app: Application) -> laravel::Result<()> {
    let mut card = Card::new().await?;
    card.dates("2026-10-01", "2026-10-05", StatementFrequency::Weekly)
        .await?;
    card.purchase(-1000, "2026-09-24").await?;
    card.purchase(-2000, "2026-09-25").await?;
    card.purchase(-4000, "2026-10-01").await?;
    card.purchase(-8000, "2026-10-02").await?;

    let figures = serde_json::to_value(card.figures_on("2026-10-03").await?)?;

    assert_matches(
        &figures["credit_card_statement"]["next_payment"],
        json!({"period_from": "2026-09-25", "closing_date": "2026-10-01", "due_date": "2026-10-05", "amount": 6000, "is_final": true}),
    );
    assert_matches(
        &figures["credit_card_statement"]["current_cycle"],
        json!({"period_from": "2026-10-02", "closing_date": "2026-10-08", "due_date": "2026-10-12", "amount": 8000}),
    );
    assert_matches(
        &figures["credit_card_usage"],
        json!({"used": 14000, "period_from": "2026-09-25", "period_to": "2026-10-08"}),
    );

    Ok(())
}

#[laravel::test]
async fn it_subtracts_refunds(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-5000, "2026-03-07").await?;
    card.purchase(1500, "2026-03-08").await?;

    assert_eq!(card.estimate_on("2026-03-10").await?["current_cycle"]["amount"], 3500);

    Ok(())
}

#[laravel::test]
async fn it_leaves_out_repayments_booked_to_a_transfer_category_and_uncategorized_inflows(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-5000, "2026-03-07").await?;
    card.repayment(20000, "2026-03-08").await?;
    card.repayment(-300, "2026-03-08").await?;
    card.row(9000, "2026-03-09", None, None).await?;
    card.row(-700, "2026-03-09", None, None).await?;

    assert_eq!(card.estimate_on("2026-03-10").await?["current_cycle"]["amount"], 5700);

    Ok(())
}

#[laravel::test]
async fn it_counts_the_parts_of_a_split_once_not_the_original(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    let mut original = card.purchase(-6000, "2026-03-07").await?;
    for amount in [-4000_i64, -2000] {
        create!(Transaction::factory() {
            user_id: card.user.id,
            account_id: card.card.id,
            category_id: card.expense.id,
            currency_code: "EUR",
            amount,
            transaction_date: d("2026-03-07"),
            split_parent_id: original.id,
        })
        .await?;
    }
    let now = laravel::now().timestamp();
    update!(original { deleted_at: now }).await?;

    assert_eq!(card.estimate_on("2026-03-10").await?["current_cycle"]["amount"], 6000);

    Ok(())
}

#[laravel::test]
async fn it_reads_the_date_the_bank_booked_a_row_not_the_one_the_user_moved_it_to(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.row(-1200, "2026-03-12", Some(card.expense.id), Some("2026-03-01"))
        .await?;

    let estimate = card.estimate_on("2026-03-10").await?;

    assert_eq!(estimate["next_payment"]["amount"], 1200);
    assert_eq!(estimate["current_cycle"]["amount"], 0);

    Ok(())
}

#[laravel::test]
async fn it_charges_the_whole_amount_whatever_share_of_the_card_the_user_owns(
    _app: Application,
) -> laravel::Result<()> {
    let mut card = Card::new().await?;
    let account = &mut card.card;
    update!(account {
        ownership_percentage: 50
    })
    .await?;
    card.purchase(-1000, "2026-03-07").await?;

    assert_eq!(card.estimate_on("2026-03-10").await?["current_cycle"]["amount"], 1000);

    Ok(())
}

#[laravel::test]
async fn it_converts_rows_in_another_currency_to_the_card_currency(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    create!(ExchangeRate::factory() {
        base_currency: "eur",
        date: d("2026-03-07"),
        rates: json!({"usd": 1.25}),
    })
    .await?;
    create!(Transaction::factory() {
        user_id: card.user.id,
        account_id: card.card.id,
        category_id: card.expense.id,
        currency_code: "USD",
        amount: -10000_i64,
        transaction_date: d("2026-03-07"),
    })
    .await?;
    card.purchase(-1000, "2026-03-07").await?;

    // 100 USD at 1.25 USD per EUR is 80 EUR.
    assert_eq!(card.estimate_on("2026-03-10").await?["current_cycle"]["amount"], 9000);

    Ok(())
}

#[laravel::test]
async fn it_ignores_other_accounts(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    let other = create!(Account::factory().credit_card() { user_id: card.user.id, currency_code: "EUR" }).await?;
    create!(Transaction::factory() {
        user_id: card.user.id,
        account_id: other.id,
        category_id: card.expense.id,
        currency_code: "EUR",
        amount: -1000_i64,
        transaction_date: d("2026-03-07"),
    })
    .await?;

    assert_eq!(card.estimate_on("2026-03-10").await?["current_cycle"]["amount"], 0);

    Ok(())
}

// Payment attribution

#[laravel::test]
async fn it_attributes_a_payment_made_between_closing_and_due_date_to_the_statement_that_just_closed(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-3000, "2026-01-10").await?;
    let previous = card.repayment(3000, "2026-02-12").await?;
    let next = card.row(1200, "2026-03-08", None, None).await?;

    assert_eq!(
        card.estimate_on("2026-03-10").await?["payments"],
        json!([
            {"transaction_id": previous.id, "date": "2026-02-12", "amount": 3000, "period_from": "2026-01-06", "closing_date": "2026-02-05", "due_date": "2026-02-20"},
            {"transaction_id": next.id, "date": "2026-03-08", "amount": 1200, "period_from": "2026-02-06", "closing_date": "2026-03-05", "due_date": "2026-03-20"},
        ])
    );

    Ok(())
}

#[laravel::test]
async fn it_attributes_a_payment_made_after_the_due_date_to_the_last_statement_closed_before_it(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.repayment(2500, "2026-02-25").await?;

    let payments = card.estimate_on("2026-03-10").await?["payments"].clone();

    assert_eq!(payments.as_array().map(Vec::len), Some(1));
    assert_matches(
        &payments[0],
        json!({"period_from": "2026-01-06", "closing_date": "2026-02-05"}),
    );

    Ok(())
}

/// The `describe` block's `beforeEach`: a weekly statement closing every Thursday and charged that
/// same Thursday, with one purchase and its repayment on the closing day.
async fn charged_the_day_it_closes() -> laravel::Result<(Card, Transaction)> {
    let mut card = Card::new().await?;
    card.dates("2026-10-15", "2026-10-15", StatementFrequency::Weekly)
        .await?;
    card.purchase(-4200, "2026-10-12").await?;
    let payment = card.repayment(4200, "2026-10-15").await?;

    Ok((card, payment))
}

#[laravel::test]
async fn it_attributes_a_payment_on_the_closing_day_to_the_statement_closing_that_day(
    _app: Application,
) -> laravel::Result<()> {
    let (card, payment) = charged_the_day_it_closes().await?;

    assert_eq!(
        card.estimate_on("2026-10-15").await?["payments"],
        json!([{"transaction_id": payment.id, "date": "2026-10-15", "amount": 4200, "period_from": "2026-10-09", "closing_date": "2026-10-15", "due_date": "2026-10-15"}])
    );

    Ok(())
}

#[laravel::test]
async fn it_charges_the_statement_closing_that_day_as_the_next_payment_already_paid(
    _app: Application,
) -> laravel::Result<()> {
    let (card, _) = charged_the_day_it_closes().await?;

    assert_eq!(
        card.estimate_on("2026-10-15").await?["next_payment"],
        json!({"period_from": "2026-10-09", "closing_date": "2026-10-15", "due_date": "2026-10-15", "amount": 4200, "is_final": false, "paid": 4200})
    );

    Ok(())
}

#[laravel::test]
async fn it_moves_on_to_the_open_cycle_the_day_after_with_the_charged_statement_settled(
    _app: Application,
) -> laravel::Result<()> {
    let (card, _) = charged_the_day_it_closes().await?;

    let estimate = card.estimate_on("2026-10-16").await?;

    assert_matches(
        &estimate["next_payment"],
        json!({"period_from": "2026-10-16", "closing_date": "2026-10-22", "due_date": "2026-10-22", "amount": 0, "is_final": false, "paid": 0}),
    );
    assert_eq!(estimate["payments"].as_array().map(Vec::len), Some(1));
    assert_matches(
        &estimate["payments"][0],
        json!({"date": "2026-10-15", "closing_date": "2026-10-15"}),
    );
    assert_matches(
        &estimate["previous_statement"],
        json!({"period_from": "2026-10-09", "closing_date": "2026-10-15", "purchases": 4200, "paid": 4200, "pending": 0}),
    );

    Ok(())
}

#[laravel::test]
async fn it_attributes_a_payment_on_the_closing_day_of_a_monthly_statement_charged_that_day(
    _app: Application,
) -> laravel::Result<()> {
    let mut card = Card::new().await?;
    card.dates("2026-03-05", "2026-03-05", StatementFrequency::Monthly)
        .await?;
    card.purchase(-3000, "2026-02-20").await?;
    card.repayment(3000, "2026-03-05").await?;

    assert_matches(
        &card.estimate_on("2026-03-10").await?["previous_statement"],
        json!({"period_from": "2026-02-06", "closing_date": "2026-03-05", "purchases": 3000, "paid": 3000, "pending": 0}),
    );

    Ok(())
}

#[laravel::test]
async fn it_reads_a_payment_on_the_date_the_bank_booked_it(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.row(2500, "2026-03-08", None, Some("2026-03-04")).await?;

    assert_matches(
        &card.estimate_on("2026-03-10").await?["payments"][0],
        json!({"date": "2026-03-04", "closing_date": "2026-02-05"}),
    );

    Ok(())
}

#[laravel::test]
async fn it_says_how_much_of_the_next_payment_is_already_paid(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-5000, "2026-02-10").await?;
    card.repayment(2000, "2026-03-08").await?;

    assert_matches(
        &card.estimate_on("2026-03-10").await?["next_payment"],
        json!({"amount": 5000, "paid": 2000}),
    );

    Ok(())
}

#[laravel::test]
async fn it_lists_neither_payments_booked_after_today_nor_transfers_out_of_the_card(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.repayment(2000, "2026-03-12").await?;
    card.repayment(-300, "2026-03-08").await?;

    assert_eq!(card.estimate_on("2026-03-10").await?["payments"], json!([]));

    Ok(())
}

#[laravel::test]
async fn it_sums_up_the_previous_statement_against_what_was_paid_on_it(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-3000, "2026-01-10").await?;
    card.purchase(-2000, "2026-02-05").await?;
    card.repayment(4000, "2026-02-12").await?;
    card.purchase(-700, "2026-02-07").await?;

    assert_eq!(
        card.estimate_on("2026-03-10").await?["previous_statement"],
        json!({
            "period_from": "2026-01-06",
            "closing_date": "2026-02-05",
            "due_date": "2026-02-20",
            "purchases": 5000,
            "paid": 4000,
            "pending": 1000,
            "has_recorded_purchases": true,
        })
    );

    Ok(())
}

#[laravel::test]
async fn it_floors_the_pending_amount_at_zero_when_a_statement_is_overpaid(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-1000, "2026-01-10").await?;
    card.repayment(4000, "2026-02-12").await?;

    assert_matches(
        &card.estimate_on("2026-03-10").await?["previous_statement"],
        json!({"purchases": 1000, "paid": 4000, "pending": 0}),
    );

    Ok(())
}

#[laravel::test]
async fn it_flags_a_paid_statement_from_before_the_card_has_any_recorded_purchase(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.repayment(4000, "2026-02-12").await?;
    card.purchase(-500, "2026-02-10").await?;

    assert_matches(
        &card.estimate_on("2026-03-10").await?["previous_statement"],
        json!({"purchases": 0, "paid": 4000, "pending": 0, "has_recorded_purchases": false}),
    );

    Ok(())
}

#[laravel::test]
async fn it_knows_an_empty_paid_statement_has_recorded_purchases_from_before_it(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-800, "2025-12-20").await?;
    card.repayment(4000, "2026-02-12").await?;

    assert_matches(
        &card.estimate_on("2026-03-10").await?["previous_statement"],
        json!({"purchases": 0, "has_recorded_purchases": true}),
    );

    Ok(())
}

// Credit usage

#[laravel::test]
async fn it_counts_the_statement_still_to_be_charged_and_the_open_cycle_as_used(
    _app: Application,
) -> laravel::Result<()> {
    let mut card = Card::new().await?;
    card.limit(10000).await?;
    card.purchase(-8000, "2026-02-05").await?;
    card.purchase(-1000, "2026-02-06").await?;
    card.purchase(-2000, "2026-03-05").await?;
    card.purchase(-4000, "2026-03-06").await?;
    card.purchase(-500, "2026-03-12").await?;

    let usage = card.usage_on("2026-03-10").await?;

    assert_matches(
        &usage,
        json!({"limit": 10000, "used": 7000, "available": 3000, "period_from": "2026-02-06", "period_to": "2026-04-05"}),
    );
    assert_eq!(usage["daily"].as_array().map(Vec::len), Some(33));
    assert_eq!(usage["daily"][0], json!({"date": "2026-02-06", "used": 1000}));
    assert_eq!(usage["daily"][27], json!({"date": "2026-03-05", "used": 3000}));
    assert_eq!(usage["daily"][32], json!({"date": "2026-03-10", "used": 7000}));

    Ok(())
}

#[laravel::test]
async fn it_subtracts_a_payment_on_the_statement_still_to_be_charged_from_the_day_it_is_booked(
    _app: Application,
) -> laravel::Result<()> {
    let mut card = Card::new().await?;
    card.limit(10000).await?;
    card.purchase(-5000, "2026-02-10").await?;
    card.purchase(-1000, "2026-03-07").await?;
    card.repayment(3000, "2026-03-08").await?;

    let usage = card.usage_on("2026-03-10").await?;

    assert_matches(&usage, json!({"used": 3000, "available": 7000}));
    assert_eq!(usage["daily"][29], json!({"date": "2026-03-07", "used": 6000}));
    assert_eq!(usage["daily"][30], json!({"date": "2026-03-08", "used": 3000}));

    Ok(())
}

#[laravel::test]
async fn it_subtracts_an_uncategorized_payment_on_the_statement_still_to_be_charged(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-5000, "2026-02-10").await?;
    card.row(5000, "2026-03-08", None, None).await?;

    assert_eq!(card.usage_on("2026-03-10").await?["used"], 0);

    Ok(())
}

#[laravel::test]
async fn it_does_not_subtract_a_payment_on_the_statement_before_the_one_still_to_be_charged(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-3000, "2026-02-10").await?;
    card.repayment(3000, "2026-02-12").await?;

    assert_eq!(card.usage_on("2026-03-10").await?["used"], 3000);

    Ok(())
}

#[laravel::test]
async fn it_does_not_subtract_a_payment_made_after_the_statement_was_charged_from_the_open_cycle(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-2500, "2026-03-15").await?;
    card.repayment(4000, "2026-03-21").await?;

    assert_eq!(card.usage_on("2026-03-25").await?["used"], 2500);

    Ok(())
}

#[laravel::test]
async fn it_does_not_subtract_a_payment_booked_after_today(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-5000, "2026-02-10").await?;
    card.repayment(5000, "2026-03-12").await?;

    assert_eq!(card.usage_on("2026-03-10").await?["used"], 5000);

    Ok(())
}

#[laravel::test]
async fn it_floors_the_usage_at_zero_when_a_payment_overpays_counting_the_purchases_after_it(
    _app: Application,
) -> laravel::Result<()> {
    let mut card = Card::new().await?;
    card.limit(10000).await?;
    card.purchase(-1000, "2026-02-10").await?;
    card.repayment(4000, "2026-03-08").await?;
    card.purchase(-500, "2026-03-09").await?;

    let usage = card.usage_on("2026-03-10").await?;

    assert_matches(&usage, json!({"used": 500, "available": 9500}));
    assert_eq!(usage["daily"][29], json!({"date": "2026-03-07", "used": 1000}));
    assert_eq!(usage["daily"][30], json!({"date": "2026-03-08", "used": 0}));
    assert_eq!(usage["daily"][31], json!({"date": "2026-03-09", "used": 500}));

    Ok(())
}

#[laravel::test]
async fn it_subtracts_a_payment_on_a_weekly_statement_still_to_be_charged(_app: Application) -> laravel::Result<()> {
    let mut card = Card::new().await?;
    card.dates("2026-03-01", "2026-03-04", StatementFrequency::Weekly)
        .await?;
    card.purchase(-2000, "2026-03-07").await?;
    card.purchase(-700, "2026-03-09").await?;
    card.repayment(2000, "2026-03-09").await?;

    assert_matches(
        &card.usage_on("2026-03-10").await?,
        json!({"used": 700, "period_from": "2026-03-02"}),
    );

    Ok(())
}

#[laravel::test]
async fn it_counts_only_the_open_cycle_once_the_last_statement_has_been_charged(
    _app: Application,
) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-1000, "2026-03-01").await?;
    card.purchase(-2500, "2026-03-15").await?;

    assert_matches(
        &card.usage_on("2026-03-21").await?,
        json!({"used": 2500, "period_from": "2026-03-06", "period_to": "2026-04-05"}),
    );

    Ok(())
}

#[laravel::test]
async fn it_counts_the_calendar_month_as_used_on_a_card_without_statement_dates(
    _app: Application,
) -> laravel::Result<()> {
    let mut card = Card::new().await?;
    let detail = &mut card.detail;
    update!(detail {
        statement_closing_date: None::<Date>,
        payment_due_date: None::<Date>,
        credit_limit: 1000_i64,
    })
    .await?;
    card.purchase(-1000, "2026-02-28").await?;
    card.purchase(-3000, "2026-03-02").await?;
    card.purchase(500, "2026-03-03").await?;
    card.repayment(20000, "2026-03-04").await?;

    let figures = serde_json::to_value(card.figures_on("2026-03-10").await?)?;

    assert_eq!(figures["credit_card_statement"], Value::Null);
    assert_matches(
        &figures["credit_card_usage"],
        json!({"limit": 1000, "used": 2500, "available": -1500, "period_from": "2026-03-01", "period_to": "2026-03-31"}),
    );
    assert_eq!(figures["credit_card_usage"]["daily"].as_array().map(Vec::len), Some(10));

    Ok(())
}

#[laravel::test]
async fn it_leaves_the_available_credit_empty_while_no_limit_is_set(_app: Application) -> laravel::Result<()> {
    let card = Card::new().await?;
    card.purchase(-1000, "2026-03-07").await?;

    assert_matches(
        &card.usage_on("2026-03-10").await?,
        json!({"limit": null, "used": 1000, "available": null}),
    );

    Ok(())
}

// The account row (`presentFor`), read by the account page once it is ported (B2c).

#[laravel::test]
async fn the_account_row_carries_the_details_the_estimate_and_the_usage(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-03-10T12:00:00Z".parse::<Timestamp>()?);
    let mut card = Card::new().await?;
    card.limit(50000).await?;
    card.purchase(-1000, "2026-03-01").await?;

    let row = Value::Object(
        CreditCardStatements::default()
            .present_for(&card.card, &card.user)
            .await?,
    );

    assert_eq!(
        row["credit_card_detail"],
        json!({"statement_closing_date": "2026-03-05", "payment_due_date": "2026-03-20", "statement_frequency": "monthly", "credit_limit": 50000})
    );
    assert_matches(
        &row["credit_card_statement"]["next_payment"],
        json!({"amount": 1000, "is_final": true}),
    );
    assert_matches(
        &row["credit_card_usage"],
        json!({"limit": 50000, "used": 1000, "available": 49000, "period_from": "2026-02-06"}),
    );

    let checking = create!(Account::factory() { user_id: card.user.id, r#type: AccountType::Checking }).await?;
    assert!(
        CreditCardStatements::default()
            .present_for(&checking, &card.user)
            .await?
            .is_empty()
    );

    Ok(())
}

// The accounts list, from `CreditCardNoBalanceTest.php`

async fn card_with_purchase(user: &User, purchase: i64, limit: Option<i64>) -> laravel::Result<Account> {
    let card = create!(Account::factory().credit_card() { user_id: user.id, currency_code: "EUR" }).await?;
    if let Some(limit) = limit {
        create!(CreditCardDetail::factory() {
            account_id: card.id,
            statement_closing_date: None::<Date>,
            payment_due_date: None::<Date>,
            credit_limit: limit,
        })
        .await?;
    }
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    create!(Transaction::factory() {
        user_id: user.id,
        account_id: card.id,
        category_id: category.id,
        currency_code: "EUR",
        amount: -purchase,
        transaction_date: d("2026-04-10"),
    })
    .await?;

    Ok(card)
}

#[laravel::test]
async fn it_sends_the_usage_of_each_credit_card_to_the_accounts_list(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-04-15T12:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory().onboarded() { currency_code: "EUR" }).await?;
    let card = card_with_purchase(&user, 124_000, Some(300_000)).await?;
    let without_limit = card_with_purchase(&user, 5000, None).await?;
    let checking = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;

    let page = app.get("/accounts").acting_as(&user).await.assert_inertia();
    page.component("Accounts/Index").missing("creditCardUsage");

    page.load_deferred_props()
        .await
        .has_count("creditCardUsage", 2)
        .equals(&format!("creditCardUsage.{}.used", card.id), 124_000)
        .equals(&format!("creditCardUsage.{}.limit", card.id), 300_000)
        .equals(&format!("creditCardUsage.{}.available", card.id), 176_000)
        .equals(&format!("creditCardUsage.{}.used", without_limit.id), 5000)
        .equals(&format!("creditCardUsage.{}.limit", without_limit.id), json!(null))
        .missing(&format!("creditCardUsage.{}", checking.id));

    Ok(())
}

#[laravel::test]
async fn the_accounts_list_sends_an_empty_usage_list_without_credit_cards(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;

    app.get("/accounts")
        .acting_as(&user)
        .await
        .assert_inertia()
        .load_deferred_props()
        .await
        .equals("creditCardUsage", json!([]));

    Ok(())
}
