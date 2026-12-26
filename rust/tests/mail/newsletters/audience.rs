//! `NewsletterAudienceTest`.

use app::config::accounts::Accounts;
use app::enums::SuppressionReason;
use app::models::{SuppressedEmailAddress, User};
use app::services::newsletters;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;

use super::{marketing, reader, soft_delete};

async fn audience_ids() -> laravel::Result<Vec<Uuid>> {
    let accounts = Accounts::current().await?;
    let mut ids: Vec<Uuid> = User::query()
        .filter(newsletters::audience(&accounts))
        .pluck(User::id)
        .await?;
    ids.sort();

    Ok(ids)
}

#[laravel::test]
async fn includes_users_who_keep_marketing_on_with_or_without_a_settings_row(_app: Application) -> laravel::Result<()> {
    let without_settings = reader(None).await?;
    let opted_in = reader(None).await?;
    marketing(&opted_in, true).await?;

    let mut expected = vec![without_settings.id, opted_in.id];
    expected.sort();
    assert_eq!(audience_ids().await?, expected);

    Ok(())
}

#[laravel::test]
async fn leaves_out_users_who_switched_marketing_off(_app: Application) -> laravel::Result<()> {
    let opted_out = reader(None).await?;
    marketing(&opted_out, false).await?;

    assert_eq!(audience_ids().await?, Vec::<Uuid>::new());

    Ok(())
}

#[laravel::test]
async fn leaves_out_suppressed_addresses_whatever_their_case(_app: Application) -> laravel::Result<()> {
    create!(User::factory() { email: "Bounced@Example.com" }).await?;
    SuppressedEmailAddress::suppress("bounced@example.com", SuppressionReason::Bounce).await?;

    assert_eq!(audience_ids().await?, Vec::<Uuid>::new());

    Ok(())
}

#[laravel::test]
async fn leaves_out_deleted_users(_app: Application) -> laravel::Result<()> {
    let mut user = reader(None).await?;
    soft_delete(&mut user).await?;

    assert_eq!(audience_ids().await?, Vec::<Uuid>::new());

    Ok(())
}

#[laravel::test]
async fn leaves_out_the_demo_press_and_reviewer_accounts(_app: Application) -> laravel::Result<()> {
    let accounts = Accounts::current().await?;
    for email in [&accounts.demo_email, &accounts.press_email, &accounts.review_email] {
        create!(User::factory() { email: email.clone() }).await?;
    }
    let reader = reader(None).await?;

    assert_eq!(audience_ids().await?, vec![reader.id]);

    Ok(())
}

#[laravel::test]
async fn counts_the_audience_per_language_version(_app: Application) -> laravel::Result<()> {
    for locale in [Some("es"), Some("es"), Some("en"), Some("fr"), None] {
        reader(locale).await?;
    }
    let opted_out = reader(Some("es")).await?;
    marketing(&opted_out, false).await?;

    assert_eq!(newsletters::audience_count_by_locale().await?, [("es", 2), ("en", 3)]);

    Ok(())
}
