//! What the regional latam price leaves out (`LatamPlanBankAggregatorTest.php`): the banks through the
//! aggregator, told from the Stripe price the subscriber pays. Stripe and the banks are always faked.

use crate::support;
use app::enums::{BankingConnectionStatus, BankingProvider, BankingSyncLogStatus, BankingSyncTrigger, PlanFeature};
use app::jobs::banking::{SyncAllBankingConnectionsJob, SyncBankingConnectionJob};
use app::models::{BankingConnection, BankingSyncLog, MAX_SCHEDULED_RETRIES, User};
use app::services::subscribed_plan;
use laravel::http::client as http;
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

/// The latam price isn't offered: what a subscriber can use follows the price they pay.
fn with_subscriptions() -> Application {
    support::with_enable_banking(app::testing::configure())
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .with_env("SUBSCRIPTION_LATAM_PRICING", "false")
        .with_env("STRIPE_SECRET", "sk_test_fake")
        .with_env("STRIPE_API_BASE", "https://api.stripe.com")
        .create()
}

const PRICES: &str = "https://api.stripe.com/v1/prices*";

fn prices() -> Value {
    json!({ "data": [
        { "id": "price_high", "lookup_key": "whisper_pro_yearly_high" },
        { "id": "price_low", "lookup_key": "whisper_pro_monthly" },
        { "id": "price_latam", "lookup_key": "whisper_pro_latam_monthly" },
    ] })
}

async fn paying(price: &str) -> laravel::Result<User> {
    let user = User::factory().onboarded().subscribed("active").create().await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        stripe_price: Some(price.to_owned())
    })
    .await?;

    Ok(user)
}

async fn reason_of(connection: &BankingConnection) -> laravel::Result<(BankingSyncLogStatus, Value)> {
    let log = BankingSyncLog::query()
        .filter(BankingSyncLog::banking_connection_id.eq(connection.id))
        .first()
        .await?
        .expect("a log");

    Ok((log.status, log.metadata.unwrap_or_default()["reason"].clone()))
}

#[laravel::test(app = with_subscriptions)]
async fn only_the_latam_price_leaves_the_bank_aggregator_out(_app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests().with(PRICES, prices());

    for (price, has_banks, paid) in [
        (
            "price_latam",
            false,
            Some(json!({ "price": 3.99, "billing_period": "month" })),
        ),
        (
            "price_high",
            true,
            Some(json!({ "price": 53.94, "billing_period": "year" })),
        ),
        (
            "price_low",
            true,
            Some(json!({ "price": 3.99, "billing_period": "month" })),
        ),
        ("price_unknown", true, None),
    ] {
        let user = paying(price).await?;
        let subscription = user.default_subscription().await?.expect("a subscription");
        assert_eq!(subscribed_plan::of(&user, &subscription).await?, paid, "{price}");
        assert_eq!(
            user.can_use_feature(PlanFeature::BankAggregator).await?,
            has_banks,
            "{price}"
        );
        for feature in [
            PlanFeature::DirectIntegrations,
            PlanFeature::AiSuggestions,
            PlanFeature::McpAccess,
            PlanFeature::ApiAccess,
        ] {
            assert!(user.can_use_feature(feature).await?, "{price} {feature:?}");
        }
    }

    let free = User::factory().onboarded().create().await?;
    for feature in [PlanFeature::BankAggregator, PlanFeature::DirectIntegrations] {
        assert!(!free.can_use_feature(feature).await?);
    }

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn a_seeded_subscription_never_asks_stripe_for_its_price(_app: Application) -> laravel::Result<()> {
    let stripe = http::fake().with(PRICES, prices());
    let user = paying("price_latam").await?;
    let mut subscription = user.default_subscription().await?.expect("a subscription");
    update!(subscription {
        stripe_id: "sub_demo_1".to_owned()
    })
    .await?;

    assert!(user.can_use_feature(PlanFeature::BankAggregator).await?);
    assert_eq!(subscribed_plan::of(&user, &subscription).await?, None);
    stripe.assert_sent_count(0);

    Ok(())
}

/// An outage never takes the banks away, and doesn't make every page wait on Stripe either.
#[laravel::test(app = with_subscriptions)]
async fn stripes_prices_are_kept_a_day_and_a_failure_five_minutes(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-01T10:00:00Z".parse::<Timestamp>()?);
    let user = paying("price_latam").await?;

    let down = http::fake().with(PRICES, 500);
    assert!(!user.pays_latam_price().await?);
    assert!(!user.pays_latam_price().await?);
    down.assert_sent_count(1);

    app.travel_to("2026-12-01T10:05:01Z".parse::<Timestamp>()?);
    let up = http::fake().with(PRICES, prices());
    assert!(user.pays_latam_price().await?);
    app.travel_to("2026-12-02T10:05:00Z".parse::<Timestamp>()?);
    assert!(user.pays_latam_price().await?);
    up.assert_sent_count(1);
    app.travel_to("2026-12-02T10:05:02Z".parse::<Timestamp>()?);
    assert!(user.pays_latam_price().await?);
    up.assert_sent_count(2);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn a_latam_subscriber_reaching_for_a_bank_is_sent_to_billing(app: Application) -> laravel::Result<()> {
    let sent = http::fake().prevent_stray_requests().with(PRICES, prices());

    app.post("/open-banking/authorize")
        .json(json!({ "aspsp_name": "Test Bank", "country": "ES" }))
        .acting_as(&paying("price_latam").await?)
        .await
        .assert_status(402)
        .assert_json(json!({ "redirect": app::http::app_url("/settings/billing").await? }));
    // Stripe's prices, and nothing to the bank.
    sent.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn the_sweep_leaves_out_a_latam_subscribers_banks_and_nothing_else(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests().with(PRICES, prices());
    let queue = queue::fake();
    let yesterday = Some(laravel::now().timestamp() - 24.hours());
    let latam = paying("price_latam").await?;
    let free = User::factory().onboarded().create().await?;
    create!(BankingConnection::factory() { user_id: latam.id, last_synced_at: yesterday }).await?;
    let mut expected = vec![
        create!(BankingConnection::factory() { user_id: latam.id, provider: BankingProvider::Binance, last_synced_at: yesterday })
            .await?
            .id,
        create!(BankingConnection::factory() { user_id: paying("price_high").await?.id, last_synced_at: yesterday })
            .await?
            .id,
        create!(BankingConnection::factory() { user_id: free.id, last_synced_at: yesterday })
            .await?
            .id,
    ];

    app.job(SyncAllBankingConnectionsJob { full_sync: false })
        .await
        .assert_succeeded();

    let mut queued: Vec<_> = queue
        .pushed::<SyncBankingConnectionJob>()
        .iter()
        .map(|job| job.banking_connection.id)
        .collect();
    queued.sort();
    expected.sort();
    assert_eq!(queued, expected);

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn a_sync_skips_a_latam_subscribers_bank_but_not_their_direct_integrations(
    app: Application,
) -> laravel::Result<()> {
    let _providers = http::fake().with(PRICES, prices()).with("*", 500);
    let latam = paying("price_latam").await?;
    let bank = create!(BankingConnection::factory() { user_id: latam.id }).await?;
    let binance =
        create!(BankingConnection::factory() { user_id: latam.id, provider: BankingProvider::Binance }).await?;
    let standard = create!(BankingConnection::factory() { user_id: paying("price_high").await?.id }).await?;
    let free = User::factory().onboarded().create().await?;
    let free = create!(BankingConnection::factory() { user_id: free.id }).await?;

    for connection in [&bank, &binance, &standard, &free] {
        let _ = app
            .job(SyncBankingConnectionJob {
                banking_connection: connection.clone(),
                full_sync: false,
                trigger: BankingSyncTrigger::Scheduled,
                psu_headers: None,
            })
            .await;
    }

    assert_eq!(
        reason_of(&bank).await?,
        (BankingSyncLogStatus::Skipped, json!("not_on_plan"))
    );
    for connection in [&binance, &standard, &free] {
        assert_ne!(reason_of(connection).await?.1, json!("not_on_plan"));
    }

    Ok(())
}

/// Old `control` arms of a past experiment pay the current price like everyone else.
#[laravel::test(app = with_subscriptions)]
async fn the_latam_price_is_quoted_to_whom_it_was_assigned_while_it_is_offered(
    _app: Application,
) -> laravel::Result<()> {
    let mut subscriptions = app::config::subscriptions::Subscriptions::current().await?;

    for (offered, arm, tier) in [
        (true, Some("latam"), "latam"),
        (false, Some("latam"), "high"),
        (true, Some("control"), "high"),
        (true, None, "high"),
    ] {
        subscriptions.latam_pricing = offered;
        assert_eq!(
            app::pricing::offered_tier(&subscriptions, arm),
            tier,
            "{offered} {arm:?}"
        );
    }

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn a_latam_subscriber_cannot_reauthorize_reconnect_or_sync_a_bank(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests().with(PRICES, prices());
    let queue = queue::fake();
    let user = paying("price_latam").await?;
    let connection = create!(BankingConnection::factory() { user_id: user.id }).await?;

    app.post(format!("/open-banking/connections/{}/reauthorize", connection.id))
        .json(json!({}))
        .acting_as(&user)
        .await
        .assert_status(402)
        .assert_json(json!({ "redirect": app::http::app_url("/settings/billing").await? }));
    app.get(format!("/open-banking/connections/{}/reconnect", connection.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/billing");
    app.post(format!("/settings/connections/{}/sync", connection.id))
        .acting_as(&user)
        .await
        .assert_redirect_to("/settings/billing")
        .assert_session_has("error", "Bank connections are available on the standard plan.");

    assert!(queue.pushed::<SyncBankingConnectionJob>().is_empty());

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn the_frontend_is_told_when_banks_are_locked_behind_the_standard_plan(app: Application) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests().with(PRICES, prices());

    for (user, locked) in [
        (paying("price_latam").await?, true),
        (paying("price_high").await?, false),
        (User::factory().onboarded().create().await?, false),
    ] {
        app.get("/settings/connections")
            .acting_as(&user)
            .await
            .assert_inertia()
            .equals("auth.bankAggregatorLocked", locked);
    }

    Ok(())
}

#[laravel::test(app = with_subscriptions)]
async fn a_latam_subscriber_is_not_asked_to_reconnect_banks_their_plan_does_not_sync(
    app: Application,
) -> laravel::Result<()> {
    let _stripe = http::fake().prevent_stray_requests().with(PRICES, prices());
    let user = paying("price_latam").await?;
    create!(BankingConnection::factory() { user_id: user.id, status: BankingConnectionStatus::Expired }).await?;
    let kraken = create!(BankingConnection::factory().error() {
        user_id: user.id, provider: BankingProvider::Kraken, consecutive_sync_failures: MAX_SCHEDULED_RETRIES,
    })
    .await?;

    app.get("/dashboard")
        .acting_as(&user)
        .await
        .assert_inertia()
        .has_count("bankConnectionIssues", 1)
        .equals("bankConnectionIssues.0.id", kraken.id);

    Ok(())
}
