//! `App\Models\Account`, its balances, details and banks, and the `BelongsToSpace` and
//! `Archivable` concerns.

use app::enums::{AccountType, PropertyType};
use app::models::concerns::{Archivable, BelongsToSpace, SoftDeletes};
use app::models::{
    Account, AccountBalance, AccountImportConfig, Bank, CreditCardDetail, ExchangeRate, LoanDetail, RealEstateDetail,
    Space, User,
};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::civil::date;

fn keys(json: &serde_json::Value) -> Vec<&str> {
    json.as_object().unwrap().keys().map(String::as_str).collect()
}

#[laravel::test]
async fn accounts_take_their_owners_current_space(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    user.refresh().await?;

    let account = Account::factory().for_(Account::user, &user).create().await?;
    assert_eq!(account.space_id, user.current_space_id);
    assert!(account.space_id.is_some());

    let shared = Space::factory().for_(Space::owner, &user).create().await?;
    let explicit = create!(Account::factory() { user_id: user.id, space_id: shared.id }).await?;
    assert_eq!(explicit.space_id, Some(shared.id));

    let mut with_new_owner = Account::factory().create().await?;
    let owner = User::find(with_new_owner.user_id).await?.unwrap();
    assert!(with_new_owner.space_id.is_some());
    with_new_owner.refresh().await?;
    assert_eq!(with_new_owner.space_id, owner.current_space_id);

    let in_shared = Account::query().filter(Account::for_space(shared.id)).get().await?;
    assert_eq!(
        in_shared.iter().map(|account| account.id).collect::<Vec<_>>(),
        [explicit.id]
    );

    Ok(())
}

#[laravel::test]
async fn accounts_serialize_as_the_frontend_reads_them(_app: Application) -> laravel::Result<()> {
    let created = Account::factory().real_estate().create().await?;
    let loan = Account::factory().loan().create().await?;
    RealEstateDetail::factory()
        .with_linked_loan(&loan)
        .for_(RealEstateDetail::account, &created)
        .create()
        .await?;
    let mut account = Account::find(created.id).await?.unwrap();
    let json = serde_json::to_value(&account)?;

    assert_eq!(
        keys(&json),
        [
            "id",
            "name",
            "currency_code",
            "type",
            "archived_at",
            "ownership_percentage",
            "ownership_applies_to_balance",
            "banking_connection_id",
            "external_account_id",
            "linked_at",
            "linked_loan_account_id",
        ]
    );
    assert_eq!(json["type"], "real_estate");
    assert_eq!(json["ownership_percentage"], 100);
    assert_eq!(json["linked_loan_account_id"], serde_json::Value::Null);

    account.load(Account::real_estate_detail).await?;
    let json = serde_json::to_value(&account)?;
    assert_eq!(json["linked_loan_account_id"], loan.id.to_string());
    assert_eq!(
        json["real_estate_detail"]["linked_loan_account_id"],
        loan.id.to_string()
    );
    assert!(json["real_estate_detail"].get("account_id").is_none());

    account
        .load((
            Account::bank,
            Account::balances,
            Account::loan_detail,
            Account::credit_card_detail,
        ))
        .await?;
    let json = serde_json::to_value(&account)?;
    assert_eq!(
        keys(&json)[11..],
        [
            "bank",
            "balances",
            "real_estate_detail",
            "loan_detail",
            "credit_card_detail"
        ]
    );
    assert_eq!(json["loan_detail"], serde_json::Value::Null);

    Ok(())
}

#[laravel::test]
async fn accounts_archive_and_take_manual_movements(_app: Application) -> laravel::Result<()> {
    let checking = Account::factory().of_type(AccountType::Checking).create().await?;
    let investment = Account::factory().of_type(AccountType::Investment).create().await?;
    let connected = Account::factory()
        .of_type(AccountType::Checking)
        .connected()
        .create()
        .await?;
    let mut archived = Account::factory()
        .of_type(AccountType::Checking)
        .archived()
        .create()
        .await?;

    assert!(checking.accepts_manual_movements());
    assert!(!investment.accepts_manual_movements());
    assert!(!connected.accepts_manual_movements() && connected.is_connected() && !connected.is_linked());
    assert!(archived.is_archived() && !archived.accepts_manual_movements());

    let archived_at = archived.archived_at.unwrap();
    assert!(archived.is_archived_on(archived_at));
    assert!(!archived.is_archived_on(archived_at - laravel::time::SignedDuration::from_secs(1)));

    let open: Vec<_> = Account::query()
        .filter(Account::not_archived())
        .pluck(Account::id)
        .await?;
    assert!(open.contains(&checking.id) && !open.contains(&archived.id));
    assert_eq!(Account::query().filter(Account::archived()).count().await?, 1);

    update!(archived {
        archived_at: None::<Timestamp>
    })
    .await?;
    assert!(!archived.is_archived());

    Ok(())
}

#[laravel::test]
async fn accounts_share_amounts_by_ownership(_app: Application) -> laravel::Result<()> {
    let full = Account::factory().create().await?;
    let half = create!(Account::factory() { ownership_percentage: 50 }).await?;
    let third = create!(Account::factory() { ownership_percentage: 33 }).await?;

    assert_eq!(full.share_of_amount(1_001), 1_001);
    assert_eq!(half.share_of_amount(1_001), 501);
    assert_eq!(half.share_of_amount(-1_001), -501);
    assert_eq!(third.share_of_amount(1_000), 330);

    Ok(())
}

#[laravel::test]
async fn accounts_show_only_the_tail_of_the_iban(_app: Application) -> laravel::Result<()> {
    let with_iban = create!(Account::factory() { iban: "ES9121000418450200051332" }).await?;
    let without = Account::factory().create().await?;

    assert_eq!(with_iban.iban_tail(), Some("1332"));
    assert_eq!(without.iban_tail(), None);
    assert!(serde_json::to_value(&with_iban)?.get("iban").is_none());

    Ok(())
}

#[laravel::test]
async fn accounts_read_the_balance_of_their_owners_today(app: Application) -> laravel::Result<()> {
    // 01:00 UTC on Dec 10 is still Dec 9 in New York.
    app.travel_to("2026-12-10T01:00:00Z".parse::<Timestamp>()?);
    let user = create!(User::factory() { timezone: "America/New_York" }).await?;
    let account = Account::factory()
        .for_(Account::user, &user)
        .with_balance()
        .create()
        .await?;
    for (day, balance) in [
        (date(2026, 12, 8), 100),
        (date(2026, 12, 9), 200),
        (date(2026, 12, 10), 300),
    ] {
        create!(AccountBalance::factory() { account_id: account.id, balance_date: day, balance }).await?;
    }

    assert_eq!(account.owner_today().await?, date(2026, 12, 9));
    assert_eq!(account.current_balance().await?, 200);

    let empty = Account::factory().create().await?;
    assert_eq!(empty.current_balance().await?, 0);

    Ok(())
}

#[laravel::test]
async fn account_details_serialize_as_the_frontend_reads_them(_app: Application) -> laravel::Result<()> {
    let card = create!(CreditCardDetail::factory() {
        statement_closing_date: date(2026, 12, 5),
        payment_due_date: date(2026, 12, 20),
        credit_limit: 150_000,
    })
    .await?;
    let card = CreditCardDetail::find(card.id).await?.unwrap();
    assert_eq!(
        serde_json::to_value(&card)?,
        serde_json::json!({
            "id": card.id,
            "statement_closing_date": "2026-12-05",
            "payment_due_date": "2026-12-20",
            "statement_frequency": "monthly",
            "credit_limit": 150_000,
        })
    );
    assert!(card.has_statement_dates() && !card.is_blank());

    let loan = create!(LoanDetail::factory() {
        annual_interest_rate: "3.5".parse::<Decimal>()?,
        start_date: date(2020, 1, 15),
    })
    .await?;
    let loan = LoanDetail::find(loan.id).await?.unwrap();
    let json = serde_json::to_value(&loan)?;
    assert_eq!(
        keys(&json),
        [
            "id",
            "annual_interest_rate",
            "loan_term_months",
            "start_date",
            "original_amount"
        ]
    );
    assert_eq!(json["annual_interest_rate"], "3.500");
    assert_eq!(json["start_date"], "2020-01-15T00:00:00.000000Z");

    let property = create!(RealEstateDetail::factory() {
        property_type: PropertyType::Residential,
        area_value: "120.5".parse::<Decimal>()?,
        revaluation_percentage: None::<Decimal>,
        purchase_date: date(2019, 6, 1),
    })
    .await?;
    let json = serde_json::to_value(RealEstateDetail::find(property.id).await?.unwrap())?;
    assert_eq!(json["area_value"], "120.50");
    assert_eq!(json["revaluation_percentage"], serde_json::Value::Null);
    assert_eq!(json["purchase_date"], "2019-06-01");
    assert_eq!(json["property_type"], "residential");

    Ok(())
}

#[laravel::test]
async fn account_balances_and_import_configs_serialize_as_the_frontend_reads_them(
    _app: Application,
) -> laravel::Result<()> {
    let balance = AccountBalance::factory()
        .with_invested_amount(500)
        .derived()
        .create()
        .await?;
    let json = serde_json::to_value(AccountBalance::find(balance.id).await?.unwrap())?;
    assert_eq!(
        keys(&json),
        [
            "id",
            "account_id",
            "balance_date",
            "balance",
            "invested_amount",
            "derived",
            "created_at",
            "updated_at"
        ]
    );
    assert_eq!(json["invested_amount"], 500);
    assert_eq!(json["derived"], true);
    assert_eq!(json["balance_date"].as_str().unwrap().len(), 10);

    let config = AccountImportConfig::factory().create().await?;
    let json = serde_json::to_value(&config)?;
    assert_eq!(json["type"], "transaction");
    assert_eq!(json["config"]["dateFormat"], "YYYY-MM-DD");

    Ok(())
}

#[laravel::test]
async fn banks_are_public_or_their_owners(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let stranger = User::factory().create().await?;
    let public = Bank::factory().create().await?;
    let own = create!(Bank::factory() { user_id: user.id }).await?;
    let foreign = create!(Bank::factory() { user_id: stranger.id }).await?;

    let available = Bank::query()
        .filter(Bank::available_for(&user) & Bank::not_deleted())
        .pluck(Bank::id)
        .await?;
    assert!(available.contains(&public.id) && available.contains(&own.id));
    assert!(!available.contains(&foreign.id));

    assert_eq!(keys(&serde_json::to_value(&own)?), ["id", "user_id", "name", "logo"]);

    Ok(())
}

#[laravel::test]
async fn real_estate_accounts_have_no_bank(_app: Application) -> laravel::Result<()> {
    let account = Account::factory().real_estate().create().await?;

    let stored = Account::find(account.id).await?.unwrap();
    assert_eq!(stored.r#type, AccountType::RealEstate);
    assert_eq!(stored.bank_id, None);
    assert_eq!(Bank::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn exchange_rates_serialize_with_the_expected_keys(_app: Application) -> laravel::Result<()> {
    let rate = create!(ExchangeRate::factory() {
        date: date(2026, 12, 9),
        rates: serde_json::json!({ "eur": 0.92, "jpy": 151 }),
    })
    .await?;
    let json = serde_json::to_value(ExchangeRate::find(rate.id).await?.unwrap())?;

    assert_eq!(
        keys(&json),
        ["id", "base_currency", "date", "rates", "created_at", "updated_at"]
    );
    assert_eq!(json["base_currency"], "usd");
    assert_eq!(json["date"], "2026-12-09T00:00:00.000000Z");
    assert_eq!(json["rates"], serde_json::json!({ "eur": 0.92, "jpy": 151 }));

    Ok(())
}

#[laravel::test]
async fn account_relations_leave_soft_deleted_rows_out(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = Account::factory()
        .for_(Account::user, &user)
        .connected()
        .create()
        .await?;
    let mut deleted = Account::factory().for_(Account::user, &user).create().await?;
    let now = laravel::now().timestamp();
    update!(deleted { deleted_at: now }).await?;
    Bank::query()
        .filter(Bank::id.eq(account.bank_id.unwrap()))
        .update()
        .deleted_at(now)
        .await?;
    app::models::BankingConnection::query()
        .filter(app::models::BankingConnection::id.eq(account.banking_connection_id.unwrap()))
        .update()
        .deleted_at(now)
        .await?;

    let mut account = Account::find(account.id).await?.unwrap();
    account.load((Account::bank, Account::banking_connection)).await?;
    assert!(account.bank.as_ref().is_none());
    assert!(account.banking_connection.as_ref().is_none());
    assert_eq!(user.accounts().pluck(Account::id).await?, [account.id]);

    Ok(())
}

/// The errors are the ones PHP's validator gives the same values.
#[laravel::test]
async fn a_broker_link_checks_its_account_number_and_isin(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let not_text = "The config.account number field must be a string.";
    let malformed = "The config.account number field format is invalid.";

    for (number, errors) in [
        (json!("0000004492"), json!(null)),
        (json!(null), json!(null)),
        (json!("５５５５５５５５５５"), json!([malformed])),
        (json!(1_234_567_890), json!([not_text])),
        (json!(5), json!([not_text, malformed])),
        (json!(["x"]), json!([not_text, malformed])),
    ] {
        let response = app
            .put(format!("/api/accounts/{}/import-config", account.id))
            .acting_as(&user)
            .json(json!({
                "type": "broker",
                "config": {
                    "broker": "myinvestor_cash",
                    "accountNumber": number,
                    "isin": "ES0000000009",
                    "lastImportedAt": "2026-11-18T10:00:00.000Z",
                },
            }))
            .await;

        assert_eq!(response.json()["errors"]["config.accountNumber"], errors, "{number}");
    }

    Ok(())
}
