//! `App\Models\BankingConnection` and its sync logs: the encrypted credentials, the scopes the
//! scheduled sync and the reconnect prompts read, and the consent helpers.

use app::actions::open_banking::{SyncFailure, require_user_action};
use app::enums::{BankingConnectionActionReason, BankingConnectionStatus, BankingProvider, BankingSyncLogStatus};
use app::mail::banking::BankingConnectionActionRequiredEmail;
use app::models::{BankingConnection, BankingSyncLog, ProviderSession, User};
use laravel::crypt;
use laravel::db::{self, col, values};
use laravel::mail;
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::json;

fn hours_from_now(hours: i64) -> Timestamp {
    laravel::now().timestamp() + hours.hours()
}

async fn ids(filter: laravel::db::Condition) -> laravel::Result<Vec<laravel::str::Uuid>> {
    BankingConnection::query()
        .filter(filter)
        .pluck(BankingConnection::id)
        .await
}

#[laravel::test]
async fn banking_connections_store_credentials_as_the_encrypted_cast_does(_app: Application) -> laravel::Result<()> {
    let connection = BankingConnection::factory()
        .api_key_provider(BankingProvider::Binance)
        .create()
        .await?;
    let token = connection.api_token.as_deref().unwrap().to_owned();
    assert!(token.starts_with("test-binance-api-key-"));

    let stored: Option<String> = db::table("banking_connections")
        .filter(col("id").eq(connection.id))
        .value("api_token")
        .await?;
    let stored = stored.unwrap();
    assert_ne!(stored, token);
    assert_eq!(crypt::decrypt_string(&stored)?, token);

    // A payload written the way PHP's `encrypted` cast writes it (`Crypt::encryptString`) loads back.
    db::table("banking_connections")
        .filter(col("id").eq(connection.id))
        .update(values! { api_secret: crypt::encrypt_string("php-secret")? })
        .await?;
    let loaded = BankingConnection::find(connection.id).await?.unwrap();
    assert_eq!(loaded.api_secret.as_deref().map(String::as_str), Some("php-secret"));

    let json = serde_json::to_value(&loaded)?;
    for hidden in [
        "api_token",
        "api_secret",
        "space_id",
        "pending_accounts_data",
        "authorization_id",
        "state_token",
        "session_id",
        "aspsp_beta",
    ] {
        assert!(json.get(hidden).is_none(), "{hidden} is hidden");
    }
    assert_eq!(json["provider"], "binance");
    assert_eq!(json["status"], "active");

    Ok(())
}

#[laravel::test]
async fn banking_connections_take_their_owners_current_space(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    user.refresh().await?;
    let connection = BankingConnection::factory()
        .for_(BankingConnection::user, &user)
        .create()
        .await?;

    assert_eq!(connection.space_id, user.current_space_id);

    Ok(())
}

#[laravel::test]
async fn banking_connections_eligible_for_a_scheduled_sync(_app: Application) -> laravel::Result<()> {
    let active = BankingConnection::factory().create().await?;
    let retrying = BankingConnection::factory().error().create().await?;
    let out_of_retries = create!(BankingConnection::factory().error() { consecutive_sync_failures: 3 }).await?;
    let lapsed = create!(BankingConnection::factory() { valid_until: hours_from_now(-1) }).await?;
    let lapsed_api_key = create!(BankingConnection::factory().api_key_provider(BankingProvider::Wise) {
        valid_until: hours_from_now(-1),
    })
    .await?;
    let backing_off = BankingConnection::factory().rate_limited().create().await?;
    let pending = BankingConnection::factory().pending().create().await?;
    let orphaned = BankingConnection::factory().create().await?;
    db::table("users")
        .filter(col("id").eq(orphaned.user_id))
        .update(values! { deleted_at: laravel::now().timestamp() })
        .await?;

    let eligible = ids(BankingConnection::eligible_for_scheduled_sync()).await?;
    for (connection, expected) in [
        (&active, true),
        (&retrying, true),
        (&out_of_retries, false),
        (&lapsed, true),
        (&lapsed_api_key, false),
        (&backing_off, false),
        (&pending, false),
        (&orphaned, false),
    ] {
        assert_eq!(eligible.contains(&connection.id), expected, "{:?}", connection.status);
    }

    assert_eq!(
        ids(BankingConnection::consent_expired_while_active()).await?,
        [lapsed.id]
    );

    Ok(())
}

#[laravel::test]
async fn banking_connections_requiring_user_action(_app: Application) -> laravel::Result<()> {
    let expired = BankingConnection::factory().expired().create().await?;
    let lapsed = create!(BankingConnection::factory().error() { valid_until: hours_from_now(-1) }).await?;
    let out_of_retries = create!(BankingConnection::factory().error() { consecutive_sync_failures: 3 }).await?;
    let rejected = BankingConnection::factory()
        .requiring_user_action(BankingConnectionActionReason::BankKeepsRejecting)
        .create()
        .await?;
    let abandoned = create!(BankingConnection::factory().pending() {
        broken_at: Some(hours_from_now(-48)), updated_at: Some(hours_from_now(-1)),
    })
    .await?;
    let reconnecting = create!(BankingConnection::factory().pending() { broken_at: Some(hours_from_now(-48)) }).await?;
    let first_connection =
        create!(BankingConnection::factory().pending() { updated_at: Some(hours_from_now(-1)) }).await?;
    let revoked = BankingConnection::factory().revoked().create().await?;
    let retrying = BankingConnection::factory().error().create().await?;
    let active = BankingConnection::factory().create().await?;

    let needing = ids(BankingConnection::requiring_user_action()).await?;
    for (connection, expected) in [
        (&expired, true),
        (&lapsed, true),
        (&out_of_retries, true),
        (&rejected, true),
        (&abandoned, true),
        (&reconnecting, false),
        (&first_connection, false),
        (&revoked, false),
        (&retrying, false),
        (&active, false),
    ] {
        assert_eq!(needing.contains(&connection.id), expected, "{:?}", connection.status);
        assert_eq!(connection.requires_user_action(), expected, "{:?}", connection.status);
    }

    let never_synced = BankingConnection::factory().pending().create().await?;
    let stale = create!(BankingConnection::factory() { last_synced_at: hours_from_now(-48) }).await?;
    let not_synced = ids(BankingConnection::not_synced_since(hours_from_now(-24))).await?;
    assert!(not_synced.contains(&never_synced.id) && not_synced.contains(&stale.id));
    assert!(!not_synced.contains(&active.id));

    Ok(())
}

#[laravel::test]
async fn a_connection_created_working_carries_no_breakage(_app: Application) -> laravel::Result<()> {
    let active = create!(BankingConnection::factory() {
        status: BankingConnectionStatus::Active,
        broken_at: Some(hours_from_now(-48)),
    })
    .await?;
    assert_eq!(active.broken_at, None);

    let broke_at = "2026-12-01T10:00:00Z".parse::<Timestamp>()?;
    let pending = create!(BankingConnection::factory().pending() { broken_at: Some(broke_at) }).await?;
    assert_eq!(pending.broken_at, Some(broke_at));

    Ok(())
}

#[laravel::test]
async fn a_connection_keeps_when_it_first_broke_until_it_works_again(app: Application) -> laravel::Result<()> {
    let broke_at = "2026-12-01T10:00:00Z".parse::<Timestamp>()?;
    app.travel_to(broke_at);
    let mut connection = BankingConnection::factory().create().await?;
    assert_eq!(connection.broken_at, None);

    update!(connection {
        status: BankingConnectionStatus::Error
    })
    .await?;
    app.travel_to("2026-12-03T10:00:00Z".parse::<Timestamp>()?);
    for status in [
        BankingConnectionStatus::Expired,
        BankingConnectionStatus::Pending,
        BankingConnectionStatus::Error,
    ] {
        update!(connection { status: status }).await?;
        assert_eq!(connection.broken_at, Some(broke_at));
    }
    update!(connection {
        status: BankingConnectionStatus::Active
    })
    .await?;
    assert_eq!(connection.broken_at, None);

    Ok(())
}

#[laravel::test]
async fn banking_connections_track_their_consent(_app: Application) -> laravel::Result<()> {
    let fresh = BankingConnection::factory().create().await?;
    let expiring = create!(BankingConnection::factory() { valid_until: hours_from_now(24 * 3) }).await?;
    let lapsed = create!(BankingConnection::factory() { valid_until: hours_from_now(-1) }).await?;
    let expired = BankingConnection::factory().expired().create().await?;
    let api_key = BankingConnection::factory()
        .api_key_provider(BankingProvider::Kraken)
        .create()
        .await?;
    let limited = BankingConnection::factory().rate_limited().create().await?;

    assert!(!fresh.is_expired() && !fresh.is_expiring_soon() && fresh.is_active());
    assert!(expiring.is_expiring_soon() && !expiring.is_expired());
    assert!(lapsed.is_expired() && !lapsed.is_expiring_soon());
    assert!(expired.is_expired());
    assert!(!api_key.is_expired() && !api_key.is_expiring_soon() && api_key.uses_api_key() && api_key.is_beta());
    assert!(limited.is_rate_limited() && !fresh.is_rate_limited());

    Ok(())
}

#[laravel::test]
async fn banking_connections_offer_only_the_pending_accounts_that_can_be_mapped(
    _app: Application,
) -> laravel::Result<()> {
    let mut connection = BankingConnection::factory().awaiting_mapping().create().await?;
    assert!(connection.has_pending_accounts());
    assert_eq!(connection.mappable_pending_accounts().len(), 1);

    update!(connection {
        pending_accounts_data: json!([{ "uid": "abc", "name": "Card" }, { "uid": "", "name": "No uid" }, { "name": "Missing" }]),
    })
    .await?;
    let mappable = connection.mappable_pending_accounts();
    assert_eq!(mappable.len(), 1);
    assert_eq!(mappable[0]["uid"], "abc");

    let active = BankingConnection::factory().create().await?;
    assert!(!active.has_pending_accounts());

    Ok(())
}

#[laravel::test]
async fn banking_connections_activate_with_a_new_session(_app: Application) -> laravel::Result<()> {
    let mut connection = create!(BankingConnection::factory().error() { consecutive_sync_failures: 3 }).await?;

    connection
        .activate_with_session(
            &serde_json::from_value(json!({
                "session_id": "session-2",
                "access": { "valid_until": "2027-03-01T10:00:00Z" },
            }))?,
            None,
        )
        .await?;
    connection.refresh().await?;

    assert_eq!(connection.status, BankingConnectionStatus::Active);
    assert_eq!(connection.session_id.as_deref(), Some("session-2"));
    assert_eq!(connection.valid_until, Some("2027-03-01T10:00:00Z".parse()?));
    assert_eq!(connection.consecutive_sync_failures, 0);
    assert_eq!(connection.error_message, None);

    Ok(())
}

#[laravel::test]
async fn banking_connections_keep_their_latest_sync_log(_app: Application) -> laravel::Result<()> {
    let connection = BankingConnection::factory().create().await?;
    for (status, minutes_ago) in [(BankingSyncLogStatus::Failed, 10), (BankingSyncLogStatus::Success, 1)] {
        create!(BankingSyncLog {
            banking_connection_id: connection.id,
            status,
            metadata: json!({ "trigger": "scheduled" }),
            created_at: laravel::now().timestamp() - (minutes_ago * 60).seconds(),
        })
        .await?;
    }

    let mut loaded = BankingConnection::find(connection.id).await?.unwrap();
    loaded.load(BankingConnection::latest_sync_log).await?;
    let latest = loaded.latest_sync_log.as_ref().cloned().unwrap();
    assert_eq!(latest.status, BankingSyncLogStatus::Success);

    let json = serde_json::to_value(&latest)?;
    assert_eq!(json["attempt"], 1);
    assert!(json["created_at"].as_str().unwrap().ends_with(".000000Z"));

    Ok(())
}

#[laravel::test]
async fn every_reason_leaves_the_status_its_notices_read_and_the_syncs_it_should(
    _app: Application,
) -> laravel::Result<()> {
    use BankingConnectionActionReason::{AuthFailed, BankKeepsRejecting, ConsentExpired, SyncKeepsFailing};
    let _mails = mail::fake();

    for (reason, status, keeps_syncing) in [
        (ConsentExpired, BankingConnectionStatus::Expired, false),
        (AuthFailed, BankingConnectionStatus::Error, false),
        (SyncKeepsFailing, BankingConnectionStatus::Error, false),
        (BankKeepsRejecting, BankingConnectionStatus::Error, true),
    ] {
        let mut connection = create!(BankingConnection::factory() {
            consecutive_sync_failures: 0, valid_until: hours_from_now(24 * 30),
        })
        .await?;
        let failure = SyncFailure {
            message: "kept".to_owned(),
            consecutive_failures: 0,
        };

        require_user_action(&mut connection, None, reason, Some(failure)).await?;

        let connection = connection.fresh().await?.expect("the connection");
        assert_eq!(connection.status, status, "{reason:?}");
        assert_eq!(connection.error_message.as_deref(), Some("kept"), "{reason:?}");
        assert_eq!(connection.required_action_reason(), Some(reason));
        assert!(connection.broken_at.is_some(), "{reason:?}");
        let eligible = ids(BankingConnection::eligible_for_scheduled_sync()).await?;
        assert_eq!(eligible.contains(&connection.id), keeps_syncing, "{reason:?}");
        let needing = ids(BankingConnection::requiring_user_action()).await?;
        assert!(needing.contains(&connection.id), "{reason:?}");
    }

    Ok(())
}

#[laravel::test]
async fn a_break_mails_the_owner_once_until_the_connection_works_again(_app: Application) -> laravel::Result<()> {
    let mails = mail::fake();
    let owner = User::factory().create().await?;
    let mut connection = create!(BankingConnection::factory() { user_id: owner.id }).await?;
    let failed = || {
        Some(SyncFailure {
            message: "It broke".to_owned(),
            consecutive_failures: 1,
        })
    };

    // Two reasons in a row are one break: the second is recorded, not mailed.
    require_user_action(
        &mut connection,
        Some(&owner),
        BankingConnectionActionReason::BankKeepsRejecting,
        failed(),
    )
    .await?;
    assert_eq!(
        connection.consecutive_sync_failures, 1,
        "it stays in the scheduled syncs"
    );
    // What a manual sync writes before it fails again.
    update!(connection {
        status: BankingConnectionStatus::Active
    })
    .await?;
    require_user_action(
        &mut connection,
        Some(&owner),
        BankingConnectionActionReason::SyncKeepsFailing,
        failed(),
    )
    .await?;
    assert_eq!(connection.consecutive_sync_failures, 3, "it leaves the scheduled syncs");
    assert_eq!(
        connection.required_action_reason(),
        Some(BankingConnectionActionReason::SyncKeepsFailing)
    );

    let reconnected: ProviderSession = serde_json::from_value(json!({ "session_id": "fresh" }))?;
    connection.activate_with_session(&reconnected, None).await?;
    assert_eq!(connection.required_action_reason(), None);
    require_user_action(
        &mut connection,
        Some(&owner),
        BankingConnectionActionReason::ConsentExpired,
        None,
    )
    .await?;

    let mailed: Vec<_> = mails
        .queued::<BankingConnectionActionRequiredEmail>()
        .iter()
        .map(|mail| (mail.to()[0].email().to_owned(), mail.mailable().reason))
        .collect();
    assert_eq!(
        mailed,
        [
            (owner.email.clone(), BankingConnectionActionReason::BankKeepsRejecting),
            (owner.email, BankingConnectionActionReason::ConsentExpired),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_connection_broken_before_reasons_were_recorded_reads_its_own_off_its_state(
    _app: Application,
) -> laravel::Result<()> {
    for (failures, reason) in [
        (3, BankingConnectionActionReason::SyncKeepsFailing),
        (4, BankingConnectionActionReason::AuthFailed),
    ] {
        let connection = create!(BankingConnection::factory().error() { consecutive_sync_failures: failures }).await?;
        assert_eq!(connection.required_action_reason(), Some(reason));
    }
    let lapsed =
        create!(BankingConnection::factory().error() { consecutive_sync_failures: 4, valid_until: hours_from_now(-1) })
            .await?;
    assert_eq!(
        lapsed.required_action_reason(),
        Some(BankingConnectionActionReason::ConsentExpired)
    );

    Ok(())
}
