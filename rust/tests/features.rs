//! The Pennant features of `app/Features` over the PHP app's `features` table, ported from
//! `tests/Feature/Onboarding/OnboardingGateCopyTest.php` and `InertiaSharedDataTest.php`.

use app::features::{self, GATE_COPY_ARMS, GateCopy, gate_copy_arm_for};
use app::models::User;
use laravel::db::{self, col, values};
use laravel::feature;
use laravel::model::create;
use laravel::testing::prelude::*;

/// Values live in the `features` table, as in production, rather than the tests' memory store.
fn app_on_the_database() -> Application {
    app::testing::configure().with_env("FEATURE_STORE", "database").create()
}

fn pennant_scope(user: &User) -> String {
    format!("App\\Models\\User|{}", user.id)
}

async fn stored(name: &str, scope: &str) -> laravel::Result<Option<String>> {
    db::table("features")
        .filter(col("name").eq(name) & col("scope").eq(scope))
        .value("value")
        .await
}

#[laravel::test(app = app_on_the_database)]
async fn a_row_pennant_wrote_turns_the_flag_on(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let now = laravel::now().timestamp();
    db::table("features")
        .insert([values! {
            name: "App\\Features\\Forecast",
            scope: pennant_scope(&user),
            value: "true",
            created_at: now,
            updated_at: now,
        }])
        .await?;

    assert!(user.features().active(features::forecast).await?);

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn the_first_check_stores_the_resolved_value_as_pennant_does(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    assert!(
        !user
            .features()
            .active(features::recurring_charges_in_transactions)
            .await?
    );
    assert_eq!(
        stored("App\\Features\\RecurringChargesInTransactions", &pennant_scope(&user))
            .await?
            .as_deref(),
        Some("false")
    );

    user.features().activate(features::forecast).await?;
    assert_eq!(
        stored("App\\Features\\Forecast", &pennant_scope(&user))
            .await?
            .as_deref(),
        Some("true")
    );

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn draws_every_user_into_one_of_the_two_trial_arms_about_half_each(_app: Application) -> laravel::Result<()> {
    let mut counts = [0_u32; 2];
    for _ in 0..300 {
        let user = User::factory().create().await?;
        let arm = gate_copy_arm_for(&user)
            .await?
            .expect("every user is in the experiment");
        counts[GATE_COPY_ARMS.iter().position(|known| *known == arm).unwrap()] += 1;
    }

    for count in counts {
        assert!((121..180).contains(&count), "an arm got {count} of 300");
    }

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn stores_the_arm_so_trial_to_paid_can_be_joined_against_it(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let arm = gate_copy_arm_for(&user).await?.unwrap();

    assert_eq!(
        stored("App\\Features\\OnboardingGateCopy", &pennant_scope(&user)).await?,
        Some(format!("\"{arm}\""))
    );
    assert_eq!(
        stored("App\\Features\\OnboardingGateCopy", "__laravel_null")
            .await?
            .as_deref(),
        Some("true")
    );

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn keeps_a_user_in_the_same_arm_across_reads(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    let first = gate_copy_arm_for(&user).await?;
    let again = app.scope(async || gate_copy_arm_for(&user).await).await?;

    assert_eq!(again, first);

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn sends_everybody_to_control_with_no_arm_once_disabled_for_all(app: Application) -> laravel::Result<()> {
    let assigned = User::factory().create().await?;
    gate_copy_arm_for(&assigned).await?;

    feature::everyone().deactivate(features::onboarding_gate_copy).await?;
    let newcomer = User::factory().create().await?;

    app.scope(async || -> laravel::Result<()> {
        assert_eq!(gate_copy_arm_for(&assigned).await?, None);
        assert_eq!(gate_copy_arm_for(&newcomer).await?, None);

        Ok(())
    })
    .await
}

#[laravel::test(app = app_on_the_database)]
async fn puts_everybody_back_in_their_own_arm_when_enabled_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let arm = gate_copy_arm_for(&user).await?;

    feature::everyone().deactivate(features::onboarding_gate_copy).await?;
    feature::everyone()
        .activate_with(features::onboarding_gate_copy, GateCopy::On(true))
        .await?;

    assert_eq!(app.scope(async || gate_copy_arm_for(&user).await).await?, arm);

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn keeps_a_user_already_stored_in_a_trial_arm_there_whatever_the_hash_says(
    _app: Application,
) -> laravel::Result<()> {
    for stored_arm in GATE_COPY_ARMS {
        let user = User::factory().create().await?;
        user.features()
            .activate_with(features::onboarding_gate_copy, GateCopy::Arm(stored_arm.to_owned()))
            .await?;

        assert_eq!(gate_copy_arm_for(&user).await?, Some(stored_arm));
    }

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn reads_a_stored_value_that_is_not_an_arm_as_out_of_the_experiment(_app: Application) -> laravel::Result<()> {
    for stored_value in ["control", "cheap"] {
        let user = User::factory().create().await?;
        user.features()
            .activate_with(features::onboarding_gate_copy, GateCopy::Arm(stored_value.to_owned()))
            .await?;

        assert_eq!(gate_copy_arm_for(&user).await?, None);
    }

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn shared_feature_flags_reflect_the_users_flags(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let other = User::factory().onboarded().create().await?;
    user.features().activate(features::forecast).await?;
    other
        .features()
        .activate(features::recurring_charges_in_transactions)
        .await?;

    app.get("/privacy")
        .acting_as(&user)
        .await
        .assert_inertia()
        .equals("features.forecast", true)
        .equals("features.recurringInTransactions", false);

    // A guest reads every flag as off, even with the null scope on.
    feature::guest::<User>()
        .activate_with(features::onboarding_gate_copy, GateCopy::On(true))
        .await?;
    app.get("/privacy")
        .await
        .assert_inertia()
        .equals("features.forecast", false);

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn the_arm_is_the_one_phps_crc32_draws(_app: Application) -> laravel::Result<()> {
    for (id, arm) in [
        ("01938c5e-0000-7000-8000-000000000001", "trial_monthly"),
        ("01938c5e-0000-7000-8000-000000000004", "trial_yearly"),
    ] {
        let id: laravel::str::Uuid = id.parse()?;
        let user = create!(User::factory() { id: id }).await?;

        assert_eq!(gate_copy_arm_for(&user).await?, Some(arm));
    }

    Ok(())
}

#[laravel::test(app = app_on_the_database)]
async fn reads_a_stored_value_of_another_type_as_out_of_the_experiment(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let now = laravel::now().timestamp();
    db::table("features")
        .insert([values! {
            name: "App\\Features\\OnboardingGateCopy",
            scope: pennant_scope(&user),
            value: "42",
            created_at: now,
            updated_at: now,
        }])
        .await?;

    assert_eq!(gate_copy_arm_for(&user).await?, None);
    assert_eq!(
        stored("App\\Features\\OnboardingGateCopy", &pennant_scope(&user))
            .await?
            .as_deref(),
        Some("42")
    );

    Ok(())
}
