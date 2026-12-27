//! The yearly suggestions and the description fingerprints (`App\Services\Forecast\
//! ForecastSuggestions`, `AnnualSuggester`, `DescriptionFingerprint`), ported from
//! `tests/Feature/Forecast/AnnualSuggesterTest.php` and `DescriptionFingerprintTest.php`.

use app::enums::{
    AccountType, CategoryType, ForecastConfidence, ForecastFrequency, ForecastSuggestionKind, RecurringChargeKind,
    RecurringChargeKindSource,
};
use app::models::{Account, Category, ForecastDismissal, ForecastRecurringKind, Transaction, User};
use app::services::forecast::recurring::RecurringCharge;
use app::services::forecast::suggestions::{self, ForecastCandidate, fingerprint};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;

fn day(text: &str) -> Date {
    text.parse().expect("a Y-m-d date")
}

// ---------------------------------------------------------------------------------------------
// DescriptionFingerprint
// ---------------------------------------------------------------------------------------------

#[test]
fn description_fingerprint_gives_the_same_fingerprint_to_charges_whose_references_and_dates_change() {
    for (name, first, second, expected) in [
        (
            "utility bill",
            "RECIBO IBERDROLA REF 88412 01/11",
            "Recibo Iberdrola ref. 90233 - 01/12",
            "recibo iberdrola",
        ),
        (
            "iban and mandate",
            "ADEUDO SEPA ES9121000418450200051332 MANDATO 7781 GIMNASIO FIT",
            "Adeudo SEPA ES7620770024003102575766 mandato 8812 Gimnasio Fit",
            "adeudo sepa gimnasio fit",
        ),
        (
            "month names",
            "CUOTA COLEGIO NOVIEMBRE 2026",
            "Cuota colegio diciembre 2026",
            "cuota colegio",
        ),
        (
            "glued punctuation",
            "NETFLIX.COM*A7X9K2",
            "NETFLIX.COM*B88ZQ1",
            "netflix com",
        ),
    ] {
        assert_eq!(fingerprint(Some(first), None), expected, "{name}: first");
        assert_eq!(fingerprint(Some(second), None), expected, "{name}: second");
    }
}

#[test]
fn description_fingerprint_keeps_accents_so_a_payee_spelt_with_them_stays_itself() {
    assert_eq!(fingerprint(Some("NÓMINA ACME SL 2026-10-30"), None), "nómina acme");
}

#[test]
fn description_fingerprint_prefers_the_creditor_name_when_the_bank_gives_one() {
    assert_eq!(
        fingerprint(Some("TRANSFERENCIA 88123"), Some("Endesa Energía S.A.")),
        "endesa energía"
    );
    assert_eq!(fingerprint(Some("Recibo Endesa 01/11"), Some("  ")), "recibo endesa");
    assert_eq!(fingerprint(Some("Recibo Endesa 01/11"), Some("0012")), "recibo endesa");
}

#[test]
fn description_fingerprint_says_nothing_stable_when_a_description_is_only_numbers_and_references() {
    assert_eq!(fingerprint(Some("REF 1234 / 01-11-2026"), None), "");
}

// ---------------------------------------------------------------------------------------------
// AnnualSuggester
// ---------------------------------------------------------------------------------------------

/// `beforeEach()`: a user with a EUR checking account.
struct World {
    user: User,
    account: Account,
}

async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() {}).await?;
    // The personal space is provisioned after the insert: read the row back.
    let user = User::find(user.id).await?.expect("the user");
    let account = create!(Account::factory() {
        user_id: user.id,
        r#type: AccountType::Checking,
        currency_code: "EUR",
    })
    .await?;

    Ok(World { user, account })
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

/// `annualCandidates()`.
async fn annual_candidates(user: &User) -> laravel::Result<Vec<ForecastCandidate>> {
    suggestions::for_user(
        user.id,
        user.current_space_id.expect("a current space"),
        day("2026-11-26"),
    )
    .await
}

#[laravel::test]
async fn annual_suggester_suggests_a_yearly_charge_seen_twice_a_year_apart_always_for_review(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    let insurance = create!(Category::factory() {
        user_id: world.user.id,
        r#type: CategoryType::Expense,
    })
    .await?;
    let first = charge(
        &world.account,
        "2025-06-10",
        -32_000,
        "MAPFRE SEGURO HOGAR POLIZA 77812",
        Some(&insurance),
    )
    .await?;
    let second = charge(
        &world.account,
        "2026-06-08",
        -34_500,
        "Mapfre Seguro Hogar poliza 77812/2026 - 08.06",
        Some(&insurance),
    )
    .await?;

    let candidates = annual_candidates(&world.user).await?;

    assert_eq!(candidates.len(), 1);
    let candidate = &candidates[0];
    assert_eq!(candidate.kind, ForecastSuggestionKind::Annual);
    assert_eq!(candidate.frequency, ForecastFrequency::Yearly);
    assert_eq!(candidate.confidence, ForecastConfidence::Review);
    assert_eq!(candidate.fingerprint.as_deref(), Some("mapfre seguro hogar poliza"));
    assert_eq!(candidate.amount, -33_250);
    assert_eq!(candidate.anchor_day, 9);
    assert_eq!(candidate.next_date, day("2027-06-09"));
    assert_eq!(candidate.category_id, Some(insurance.id));
    assert_eq!(candidate.transaction_ids, [first.id, second.id]);

    Ok(())
}

#[laravel::test]
async fn annual_suggester_suggests_nothing_without_strict_proof(_app: Application) -> laravel::Result<()> {
    let cases: [(&str, &[(&str, i64)]); 8] = [
        (
            "charged in between",
            &[
                ("2025-06-10", -14_000),
                ("2025-12-01", -14_000),
                ("2026-06-09", -14_000),
            ],
        ),
        (
            "amount moved more than 15 %",
            &[("2025-06-10", -14_000), ("2026-06-09", -17_000)],
        ),
        ("nine months apart", &[("2025-09-10", -14_000), ("2026-06-09", -14_000)]),
        (
            "fourteen months apart",
            &[("2025-05-10", -14_000), ("2026-07-12", -14_000)],
        ),
        ("seen once", &[("2026-06-09", -14_000)]),
        (
            "a third charge earlier",
            &[
                ("2025-05-02", -14_000),
                ("2025-06-10", -14_000),
                ("2026-06-09", -14_000),
            ],
        ),
        ("under 30 a year", &[("2025-06-10", -2500), ("2026-06-09", -2500)]),
        (
            "next one long overdue",
            &[("2024-11-01", -14_000), ("2025-11-01", -14_000)],
        ),
    ];

    for (name, charges) in cases {
        let world = world().await?;
        for (date, amount) in charges {
            charge(&world.account, date, *amount, "IMPUESTO CIRCULACION AYTO", None).await?;
        }

        assert!(annual_candidates(&world.user).await?.is_empty(), "{name}");
    }

    Ok(())
}

#[laravel::test]
async fn annual_suggester_does_not_suggest_a_yearly_charge_without_a_fingerprint(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    charge(&world.account, "2025-06-10", -32_000, "77812 / 10-06", None).await?;
    charge(&world.account, "2026-06-09", -32_000, "90233 / 09-06", None).await?;

    assert!(annual_candidates(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn annual_suggester_does_not_suggest_a_yearly_charge_the_user_said_is_not_recurring(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    charge(&world.account, "2025-06-10", -32_000, "MAPFRE SEGURO HOGAR", None).await?;
    charge(&world.account, "2026-06-09", -32_000, "MAPFRE SEGURO HOGAR", None).await?;
    let candidates = annual_candidates(&world.user).await?;
    create!(ForecastRecurringKind {
        user_id: world.user.id,
        charge_key: RecurringCharge::key_of(candidates[0].account_id, &candidates[0].identity()),
        kind: Some(RecurringChargeKind::NotRecurring),
        source: RecurringChargeKindSource::User,
    })
    .await?;

    assert!(annual_candidates(&world.user).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn annual_suggester_does_not_suggest_again_a_yearly_charge_the_user_dismissed(
    _app: Application,
) -> laravel::Result<()> {
    let world = world().await?;
    charge(&world.account, "2025-06-10", -32_000, "MAPFRE SEGURO HOGAR", None).await?;
    charge(&world.account, "2026-06-09", -32_000, "MAPFRE SEGURO HOGAR", None).await?;
    create!(ForecastDismissal::factory() {
        user_id: world.user.id,
        fingerprint: "mapfre seguro hogar",
        kind: ForecastSuggestionKind::Annual,
    })
    .await?;

    assert!(annual_candidates(&world.user).await?.is_empty());

    Ok(())
}
