//! `App\Models\User`, ported from the PHP app's model tests: `SpaceFoundationTest`,
//! `RouteNotificationForMailTest`, `BudgetOwnerTimezoneTest`'s `User::localToday` and
//! `SesFeedbackTest`'s suppression check.

use app::config::accounts::Accounts;
use app::models::concerns::SoftDeletes;
use app::models::{Space, User, UserSetting};
use laravel::db::{self, values};
use laravel::mail::Address;
use laravel::model::{create, update};
use laravel::notification::ReceivesMail;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

#[laravel::test]
async fn users_get_a_personal_space_when_created(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    user.refresh().await?;
    user.load(User::personal_space).await?;

    let personal = user.personal_space.as_ref().cloned().expect("a personal space");
    assert!(personal.personal);
    assert_eq!(personal.name, "Personal");
    assert_eq!(user.current_space_id, Some(personal.id));
    assert_eq!(user.active_space().await?.id, personal.id);

    Ok(())
}

#[laravel::test]
async fn users_active_space_falls_back_to_personal_when_the_pointer_is_stale(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    let foreign = Space::factory().create().await?;
    update!(user {
        current_space_id: foreign.id
    })
    .quietly()
    .await?;

    let active = user.active_space().await?;

    assert!(active.personal);
    assert_eq!(active.owner_id, user.id);
    assert_eq!(user.fresh().await?.unwrap().current_space_id, Some(active.id));

    Ok(())
}

#[laravel::test]
async fn users_active_space_keeps_a_shared_space_they_are_a_member_of(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    let shared = Space::factory().create().await?;
    shared.add_member(&user, "member").await?;
    update!(user {
        current_space_id: shared.id
    })
    .quietly()
    .await?;

    assert_eq!(user.active_space().await?.id, shared.id);

    Ok(())
}

#[laravel::test]
async fn users_provisioning_a_personal_space_twice_keeps_one(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    user.refresh().await?;

    let space = user.provision_personal_space().await?;

    assert_eq!(Some(space.id), user.current_space_id);
    assert_eq!(user.owned_spaces().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn users_accessible_spaces_list_owned_and_member_spaces_personal_first(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let owned = create!(Space::factory() { owner_id: user.id, name: "Abacus" }).await?;
    let joined = create!(Space::factory() { name: "Zebra" }).await?;
    joined.add_member(&user, "member").await?;
    Space::factory().create().await?;

    let names: Vec<String> = user
        .accessible_spaces()
        .await?
        .into_iter()
        .map(|space| space.name)
        .collect();

    assert_eq!(names, ["Personal", owned.name.as_str(), "Zebra"]);

    Ok(())
}

#[laravel::test]
async fn users_mail_address_is_the_email_when_valid(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "valid@example.com" }).await?;

    assert_eq!(user.mail_address(), Some(Address::new("valid@example.com")));

    Ok(())
}

#[laravel::test]
async fn users_mail_address_is_skipped_when_the_email_cannot_be_parsed(_app: Application) -> laravel::Result<()> {
    for email in ["not-an-email", " "] {
        let mut user = User::factory().create().await?;
        update!(user { email }).quietly().await?;

        assert_eq!(user.mail_address(), None, "{email:?}");
    }

    Ok(())
}

#[laravel::test]
async fn users_mail_address_is_trimmed(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    update!(user {
        email: "  spaced@example.com\n"
    })
    .quietly()
    .await?;

    assert_eq!(user.mail_address(), Some(Address::new("spaced@example.com")));

    Ok(())
}

#[laravel::test]
async fn users_with_a_suppressed_address_cannot_receive_emails(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { email: "gone@example.com" }).await?;

    assert!(user.can_receive_emails().await?);

    let now = laravel::now().timestamp();
    db::table("suppressed_email_addresses")
        .insert(values! {
            id: laravel::str::uuid7(),
            email: "gone@example.com",
            reason: "bounce",
            suppressed_at: now,
            created_at: now,
            updated_at: now,
        })
        .await?;

    assert!(!user.can_receive_emails().await?);

    Ok(())
}

#[laravel::test]
async fn users_deleted_cannot_receive_emails(_app: Application) -> laravel::Result<()> {
    let user = create!(User::factory() { deleted_at: laravel::now().timestamp() }).await?;

    assert!(user.is_deleted());
    assert!(!user.can_receive_emails().await?);
    assert_eq!(user.mail_address(), None);
    assert!(
        !User::query()
            .filter(User::not_deleted() & User::id.eq(user.id))
            .exists()
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn users_local_today_reads_the_date_on_their_wall_clock(app: Application) -> laravel::Result<()> {
    for (timezone, now, expected) in [
        (
            Some("America/Argentina/Buenos_Aires"),
            "2026-11-01T00:30:00Z",
            "2026-10-31",
        ),
        (Some("UTC"), "2026-11-01T00:30:00Z", "2026-11-01"),
        (Some("Asia/Tokyo"), "2026-10-31T16:00:00Z", "2026-11-01"),
        (None, "2026-11-01T00:30:00Z", "2026-11-01"),
        (Some("Mars/Olympus_Mons"), "2026-11-01T00:30:00Z", "2026-11-01"),
        (Some("-05:00"), "2026-11-01T00:30:00Z", "2026-10-31"),
    ] {
        app.travel_to(now.parse::<Timestamp>()?);
        let user = create!(User::factory() { timezone }).await?;

        assert_eq!(user.local_today().to_string(), expected, "{timezone:?}");
    }

    Ok(())
}

#[laravel::test]
async fn users_valid_timezone_only_reports_one_it_can_parse(_app: Application) -> laravel::Result<()> {
    let tokyo = create!(User::factory() { timezone: "Asia/Tokyo" }).await?;
    let mars = create!(User::factory() { timezone: "Mars/Olympus_Mons" }).await?;
    let unknown = User::factory().create().await?;

    assert_eq!(
        tokyo
            .valid_timezone()
            .and_then(|zone| zone.iana_name().map(str::to_owned))
            .as_deref(),
        Some("Asia/Tokyo")
    );
    assert!(mars.valid_timezone().is_none());
    assert!(unknown.valid_timezone().is_none());
    assert_eq!(mars.local_timezone().iana_name(), Some("UTC"));

    Ok(())
}

#[laravel::test]
async fn users_email_preferences_default_to_on_without_a_settings_row(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    user.load(User::setting).await?;

    assert!(user.wants_marketing_emails());
    assert!(user.wants_monthly_summary_email());
    assert!(user.wants_achievements_email());
    assert!(user.wants_bank_transactions_synced_email());
    assert!(user.wants_inactive_no_bank_email());
    assert!(user.wants_forecast_alert_email());
    assert!(user.wants_savings_goal_reminders_by_default());

    Ok(())
}

#[laravel::test]
async fn users_email_preferences_follow_their_settings_row(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    create!(UserSetting::factory() { user_id: user.id, notify_marketing: false, forecast_notify_email: false }).await?;
    user.load(User::setting).await?;

    assert!(!user.wants_marketing_emails());
    assert!(!user.wants_forecast_alert_email());
    assert!(user.wants_monthly_summary_email());

    Ok(())
}

#[laravel::test]
async fn users_shared_and_admin_accounts_are_recognised(_app: Application) -> laravel::Result<()> {
    let accounts = Accounts {
        demo_enabled: true,
        demo_email: "demo@whisper.money".into(),
        demo_password: "demo".into(),
        press_email: "prensa@whisper.money".into(),
        press_password: None,
        review_email: "openai-review@whisper.money".into(),
        review_password: None,
        admin_emails: vec!["boss@example.com".into()],
    };
    let press = create!(User::factory() { email: "prensa@whisper.money" }).await?;
    let admin = create!(User::factory() { email: "Boss@Example.com" }).await?;

    assert!(press.is_press_account(&accounts));
    assert!(!press.is_demo_account(&accounts));
    assert!(!press.is_restricted_demo_account(&accounts));
    assert!(press.is_restricted_shared_account(&accounts));
    assert!(admin.is_admin(&accounts));
    assert!(!press.is_admin(&accounts));

    let listed = User::query()
        .filter(User::excluding_shared_accounts(&accounts) & User::id.is_in([press.id, admin.id]))
        .pluck(User::id)
        .await?;
    assert_eq!(listed, [admin.id]);

    Ok(())
}

#[laravel::test]
async fn users_serialize_without_the_hidden_columns(_app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let json = serde_json::to_value(&user)?;

    for hidden in [
        "password",
        "two_factor_secret",
        "two_factor_recovery_codes",
        "remember_token",
        "stripe_id",
        "pm_type",
        "pm_last_four",
        "trial_ends_at",
        "price_arm",
        "signup_plan",
    ] {
        assert!(json.get(hidden).is_none(), "{hidden} leaked");
    }
    assert_eq!(json["locale"], "en");
    assert!(json["onboarded_at"].as_str().unwrap().ends_with(".000000Z"));

    Ok(())
}

fn with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[laravel::test(app = with_subscriptions)]
async fn users_press_account_is_recognised_without_the_demo_restrictions(_app: Application) -> laravel::Result<()> {
    let press = create!(User::factory().onboarded().subscribed("active") { email: "prensa@whisper.money" }).await?;
    db::table("subscriptions")
        .filter(db::col("user_id").eq(press.id))
        .update(db::values! { stripe_id: format!("sub_press_{}", press.id) })
        .await?;
    let accounts = Accounts::current().await?;

    assert!(press.is_press_account(&accounts));
    assert!(!press.is_demo_account(&accounts));
    assert!(!press.is_restricted_demo_account(&accounts));
    assert!(press.is_restricted_shared_account(&accounts));
    assert!(press.has_seeded_subscription().await?);
    assert!(press.has_pro_plan().await?);

    Ok(())
}

/// `BackfillUserCurrencyCodeCommandTest`: the currency is read everywhere without a fallback.
#[laravel::test]
async fn it_relies_on_a_currency_column_that_cannot_be_null(_app: Application) -> laravel::Result<()> {
    let column: (String, Option<String>) = db::table("information_schema.columns")
        .select([
            db::raw!("cast(is_nullable as char)"),
            db::raw!("cast(column_default as char)"),
        ])
        .filter(db::raw!(
            "table_schema = database() and table_name = 'users' and column_name = 'currency_code'"
        ))
        .first()
        .await?
        .expect("the column");

    assert_eq!(column, ("NO".to_owned(), Some("USD".to_owned())));

    Ok(())
}

/// `ForecastModelsTest`: a settings row that never named the preference.
#[laravel::test]
async fn the_forecast_email_preference_defaults_to_on(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    create!(UserSetting { user_id: user.id }).await?;
    user.load(User::setting).await?;

    assert!(user.wants_forecast_alert_email());

    Ok(())
}
