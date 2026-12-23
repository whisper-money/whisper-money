//! What the recurring detector finds in the history (`App\Services\Forecast\RecurringDetector`),
//! ported from `tests/Feature/Forecast/RecurringDetectorTest.php`.

use app::enums::{AccountType, CategoryType, ForecastConfidence, ForecastFrequency, ForecastSuggestionKind};
use app::models::{Account, Category, ForecastAccountSetting, Space, Transaction, User};
use app::services::forecast::calendar::{add_months, month_start};
use app::services::forecast::recurring::detect;
use app::services::forecast::suggestions::{ForecastCandidate, groups};
use app::services::forecast::{history, plan, transfers};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;

const DETECTION_TODAY: &str = "2026-11-26";

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

struct World {
    user: User,
    account: Account,
}

/// `beforeEach()`: a user with a EUR checking account.
async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() {}).await?;
    // The personal space is provisioned after the insert: read the row back.
    let user = User::find(user.id).await?.expect("the user");
    let account = account_of(&user, AccountType::Checking).await?;

    Ok(World { user, account })
}

async fn account_of(user: &User, kind: AccountType) -> laravel::Result<Account> {
    create!(Account::factory() { user_id: user.id, r#type: kind, currency_code: "EUR" }).await
}

/// `forecastCharge()`.
async fn charge(
    account: &Account,
    on: &str,
    amount: i64,
    description: &str,
    category: Option<&Category>,
) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: account.user_id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        description: description,
        transaction_date: day(on),
        amount,
        currency_code: &account.currency_code,
    })
    .await
}

/// `forecastMonthlyCharges()`: the same charge on the same day of each month, `step` months apart,
/// with an amount and a description per index.
async fn monthly_with(
    account: &Account,
    first: &str,
    months: i32,
    step: i32,
    amount: impl Fn(i32) -> i64,
    description: impl Fn(i32, &str) -> String,
    category: Option<&Category>,
) -> laravel::Result<Vec<Transaction>> {
    let mut charges = Vec::new();
    for index in 0..months {
        let date = add_months(day(first), index * step).to_string();
        charges.push(charge(account, &date, amount(index), &description(index, &date), category).await?);
    }

    Ok(charges)
}

async fn monthly(
    account: &Account,
    first: &str,
    months: i32,
    amount: i64,
    description: &str,
) -> laravel::Result<Vec<Transaction>> {
    monthly_with(
        account,
        first,
        months,
        1,
        |_| amount,
        |_, _| description.to_owned(),
        None,
    )
    .await
}

/// `forecastExpenseCategory()`.
async fn category_of(user: &User, kind: CategoryType) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: kind }).await
}

/// `recurringCandidates()`: what the detector finds in the last 18 months of the accounts the
/// forecast includes.
async fn recurring_candidates(user: &User) -> laravel::Result<Vec<ForecastCandidate>> {
    let space_id = user.current_space_id.expect("a current space");
    let today = day(DETECTION_TODAY);
    let settings = plan::settings(user.id, space_id).await?;
    let account_ids: Vec<_> = plan::included(user.id, space_id, &settings)
        .await?
        .iter()
        .map(|account| account.id)
        .collect();
    let transactions =
        history::transactions(user.id, space_id, month_start(today, -18), today, Some(&account_ids)).await?;

    Ok(detect(&groups(&transactions), &transfers::pair(&transactions), today))
}

/// `candidateNamed()`.
async fn candidate_named(user: &User, fingerprint: &str) -> laravel::Result<Option<ForecastCandidate>> {
    Ok(recurring_candidates(user)
        .await?
        .into_iter()
        .find(|candidate| candidate.fingerprint.as_deref() == Some(fingerprint)))
}

#[laravel::test]
async fn recurring_detector_finds_a_monthly_bill_whose_references_and_dates_change_every_month(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let utilities = category_of(&world.user, CategoryType::Expense).await?;
    let amounts = [
        -6012, -6100, -6230, -6050, -6120, -6300, -6450, -6200, -6110, -6400, -6290,
    ];
    let charges = monthly_with(
        &world.account,
        "2026-01-03",
        11,
        1,
        |index| amounts[index as usize],
        |index, date| {
            format!(
                "RECIBO IBERDROLA REF {} {}/{}",
                88412 + index * 911,
                &date[8..10],
                &date[5..7]
            )
        },
        Some(&utilities),
    )
    .await?;

    let candidate = candidate_named(&world.user, "recibo iberdrola")
        .await?
        .expect("a candidate");

    assert_eq!(candidate.kind, ForecastSuggestionKind::Recurring);
    assert_eq!(candidate.frequency, ForecastFrequency::Monthly);
    assert_eq!(candidate.account_id, world.account.id);
    assert_eq!(candidate.amount, -6267);
    assert_eq!(candidate.amount_tolerance, 627);
    assert_eq!(candidate.anchor_day, 3);
    assert_eq!(candidate.next_date, day("2026-12-03"));
    assert_eq!(candidate.last_charged_on, day("2026-11-03"));
    assert_eq!(candidate.confidence, ForecastConfidence::High);
    assert_eq!(candidate.category_id, Some(utilities.id));
    assert_eq!(candidate.currency_code, "EUR");
    assert_eq!(
        candidate.transaction_ids,
        charges.iter().map(|charge| charge.id).collect::<Vec<_>>()
    );

    Ok(())
}

#[laravel::test]
async fn recurring_detector_tells_bimonthly_and_quarterly_bills_from_monthly_ones(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    monthly_with(
        &world.account,
        "2026-01-15",
        6,
        2,
        |_| -3800,
        |_, _| "CANAL ISABEL II AGUA".to_owned(),
        None,
    )
    .await?;
    monthly_with(
        &world.account,
        "2025-11-20",
        5,
        3,
        |_| -12_000,
        |_, _| "COMUNIDAD PROPIETARIOS".to_owned(),
        None,
    )
    .await?;

    let water = candidate_named(&world.user, "canal isabel agua").await?.expect("water");
    let community = candidate_named(&world.user, "comunidad propietarios")
        .await?
        .expect("community");

    assert_eq!(water.frequency, ForecastFrequency::Bimonthly);
    assert_eq!(water.next_date, day("2027-01-15"));
    assert_eq!(community.frequency, ForecastFrequency::Quarterly);
    assert_eq!(community.next_date, day("2027-02-20"));

    Ok(())
}

#[laravel::test]
async fn recurring_detector_ignores_frequent_shopping_and_subscriptions_that_stopped(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let mut date = day("2026-06-01");
    let mut amount = 2000;
    while date <= day("2026-11-24") {
        charge(
            &world.account,
            &date.to_string(),
            -amount,
            "COMPRA TARJ MERCADONA",
            None,
        )
        .await?;
        // Amounts that wander between 20.00 and 90.00, as the PHP random ones do.
        amount = 2000 + (amount * 7 + 1300) % 7000;
        date = date.saturating_add(7.days());
    }
    monthly(&world.account, "2026-01-12", 6, -1099, "SPOTIFY P1A2B3").await?;

    assert!(recurring_candidates(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn recurring_detector_needs_at_least_three_charges(_app: Application) -> laravel::Result<()> {
    let world = world().await?;
    monthly(&world.account, "2026-09-12", 2, -1099, "DISNEY PLUS").await?;

    assert!(recurring_candidates(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn recurring_detector_falls_back_to_amount_and_day_when_a_description_says_nothing_stable(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let amounts = [-80_000, -80_000, -80_000, -80_000, -81_000, -80_000, -80_000, -80_000];
    monthly_with(
        &world.account,
        "2026-04-01",
        8,
        1,
        |index| amounts[index as usize],
        |index, _| format!("{} / 01-{}", 88412 + index, index + 4),
        None,
    )
    .await?;

    let candidates = recurring_candidates(&world.user).await?;

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].fingerprint, None);
    assert_eq!(candidates[0].confidence, ForecastConfidence::Review);
    assert_eq!(candidates[0].frequency, ForecastFrequency::Monthly);
    assert_eq!(candidates[0].amount, -80_000);
    assert_eq!(candidates[0].identity(), format!("~{}:out:1", world.account.id));

    Ok(())
}

#[laravel::test]
async fn recurring_detector_does_not_group_charges_by_amount_when_their_description_names_a_payee(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    monthly_with(
        &world.account,
        "2026-03-10",
        9,
        1,
        |_| -4500,
        |index, _| {
            format!(
                "COMPRA TIENDA {}ZUL",
                char::from(b'A' + u8::try_from(index).expect("a small index"))
            )
        },
        None,
    )
    .await?;

    assert!(recurring_candidates(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn recurring_detector_reads_a_salary_paid_around_the_turn_of_the_month_as_one_schedule(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    for date in [
        "2026-05-31",
        "2026-06-30",
        "2026-07-31",
        "2026-09-01",
        "2026-09-30",
        "2026-10-31",
    ] {
        charge(&world.account, date, 250_000, "NOMINA ACME SL", None).await?;
    }

    let candidate = candidate_named(&world.user, "nomina acme").await?.expect("a candidate");

    assert_eq!(candidate.kind, ForecastSuggestionKind::Recurring);
    assert_eq!(candidate.amount, 250_000);
    assert_eq!(candidate.anchor_day, 31);
    assert_eq!(candidate.next_date, day("2026-11-30"));

    Ok(())
}

#[laravel::test]
async fn recurring_detector_continues_after_the_occurrence_an_early_charge_paid(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    for date in [
        "2026-06-01",
        "2026-07-01",
        "2026-08-01",
        "2026-08-31",
        "2026-10-01",
        "2026-10-30",
    ] {
        charge(&world.account, date, 180_000, "NOMINA GLOBEX", None).await?;
    }

    let candidate = candidate_named(&world.user, "nomina globex")
        .await?
        .expect("a candidate");

    assert_eq!(candidate.anchor_day, 1);
    assert_eq!(candidate.next_date, day("2026-12-01"));

    Ok(())
}

#[laravel::test]
async fn recurring_detector_proposes_a_transfer_between_two_accounts_once_from_the_account_it_leaves(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let savings = account_of(&world.user, AccountType::Savings).await?;
    monthly(&world.account, "2026-05-05", 7, -50_000, "TRASPASO A CUENTA AHORRO").await?;
    monthly(&savings, "2026-05-06", 7, 50_000, "TRASPASO RECIBIDO").await?;

    let candidates = recurring_candidates(&world.user).await?;

    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].kind, ForecastSuggestionKind::Transfer);
    assert_eq!(candidates[0].account_id, world.account.id);
    assert_eq!(candidates[0].destination_account_id, Some(savings.id));
    assert!(!candidates[0].destination_unknown);

    Ok(())
}

#[laravel::test]
async fn recurring_detector_flags_a_transfer_whose_other_side_is_not_in_the_app(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let investment = category_of(&world.user, CategoryType::Investment).await?;
    monthly_with(
        &world.account,
        "2026-05-02",
        7,
        1,
        |_| -20_000,
        |_, _| "INDEXA CAPITAL APORTACION".to_owned(),
        Some(&investment),
    )
    .await?;

    let candidate = candidate_named(&world.user, "indexa capital aportacion")
        .await?
        .expect("a candidate");

    assert_eq!(candidate.kind, ForecastSuggestionKind::Transfer);
    assert_eq!(candidate.destination_account_id, None);
    assert!(candidate.destination_unknown);

    Ok(())
}

#[laravel::test]
async fn recurring_detector_reads_only_the_users_own_transactions_in_the_space(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let partner = create!(User::factory() {}).await?;
    let partner_account = create!(Account::factory() {
        user_id: partner.id,
        r#type: AccountType::Checking,
        space_id: world.user.current_space_id,
        currency_code: "EUR",
    })
    .await?;
    monthly(&partner_account, "2026-03-08", 9, -1299, "NETFLIX.COM").await?;

    let other_space = create!(Space::factory() {}).await?;
    let elsewhere = create!(Account::factory() {
        user_id: world.user.id,
        r#type: AccountType::Checking,
        space_id: other_space.id,
        currency_code: "EUR",
    })
    .await?;
    monthly(&elsewhere, "2026-03-08", 9, -1299, "HBO MAX").await?;

    assert!(recurring_candidates(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn recurring_detector_keeps_a_tolerance_of_a_tenth_of_the_amount_for_a_charge_that_never_moved(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    monthly(&world.account, "2026-05-08", 7, -1099, "NETFLIX.COM").await?;

    let candidate = candidate_named(&world.user, "netflix com").await?.expect("a candidate");

    assert_eq!(candidate.amount_tolerance, 110);

    Ok(())
}

#[laravel::test]
async fn recurring_detector_reads_nothing_from_an_account_the_user_left_out_of_the_forecast(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    create!(ForecastAccountSetting::factory() { account_id: world.account.id, included: false }).await?;
    monthly(&world.account, "2026-03-08", 9, -1299, "NETFLIX.COM").await?;

    assert!(recurring_candidates(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn recurring_detector_tells_semiannual_bills_from_quarterly_and_yearly_ones(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let ibi = |_, _: &str| "IBI AYUNTAMIENTO".to_owned();
    monthly_with(&world.account, "2025-06-03", 3, 6, |_| -24_000, ibi, None).await?;

    let bill = candidate_named(&world.user, "ibi ayuntamiento")
        .await?
        .expect("the bill");

    assert_eq!(bill.frequency, ForecastFrequency::Semiannual);
    assert_eq!(bill.next_date, day("2026-12-03"));

    Ok(())
}

#[laravel::test]
async fn recurring_detector_ignores_three_purchases_that_fall_a_quarter_apart_by_chance(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    for (date, amount) in [("2026-04-17", -1190), ("2026-07-11", -510), ("2026-10-14", -160)] {
        charge(&world.account, date, amount, "BAZAR LA NAVAL", None).await?;
    }

    assert!(recurring_candidates(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn recurring_detector_finds_a_bill_with_only_three_charges_whose_amount_moves_less_than_half(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let amounts = |index| [-1190, -1000, -600][usize::try_from(index).expect("an index")];
    let insurance = |_, _: &str| "SEGURO HOGAR MAPFRE".to_owned();
    monthly_with(&world.account, "2026-04-17", 3, 3, amounts, insurance, None).await?;

    let bill = candidate_named(&world.user, "seguro hogar mapfre")
        .await?
        .expect("the bill");

    assert_eq!(bill.frequency, ForecastFrequency::Quarterly);
    assert_eq!(bill.confidence, ForecastConfidence::Review);

    Ok(())
}

#[laravel::test]
async fn recurring_detector_finds_a_bill_of_four_charges_or_more_however_much_its_amount_moves(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let amounts = |index| [-45_000, -3200, -120_000, -900, -61_000, -15_000][usize::try_from(index).expect("an index")];
    let card = |_, _: &str| "PAGO TARJETA CREDITO".to_owned();
    monthly_with(&world.account, "2026-06-05", 6, 1, amounts, card, None).await?;

    let bill = candidate_named(&world.user, "pago tarjeta credito")
        .await?
        .expect("the bill");

    assert_eq!(bill.frequency, ForecastFrequency::Monthly);
    assert_eq!(bill.confidence, ForecastConfidence::Review);

    Ok(())
}
