//! Newsletters (`tests/Feature/Newsletters`): who gets one, its trip from draft to sent, the copy
//! each reader gets and its open pixel, and the two commands. `cross_check` replays PHP's copies
//! over random newsletters and readers, `send_cross_check` its fan-out and sends over random
//! audiences.

#[path = "newsletters/audience.rs"]
mod audience;
#[path = "newsletters/commands.rs"]
mod commands;
#[path = "newsletters/cross_check.rs"]
mod cross_check;
#[path = "newsletters/mail.rs"]
mod mail;
#[path = "newsletters/send_cross_check.rs"]
mod send_cross_check;
#[path = "newsletters/send_job.rs"]
mod send_job;
#[path = "newsletters/service.rs"]
mod service;
#[path = "newsletters/tracking.rs"]
mod tracking;

use app::models::{Newsletter, NewsletterRecipient, User, UserSetting};
use laravel::model::{create, update};
use laravel::str::Uuid;

/// A reader of `locale`.
pub async fn reader(locale: Option<&str>) -> laravel::Result<User> {
    create!(User::factory() { locale: locale.map(str::to_owned) }).await
}

/// `UserSetting::factory()->for($user)->create(['notify_marketing' => $on])`.
pub async fn marketing(user: &User, on: bool) -> laravel::Result<()> {
    create!(UserSetting::factory() { user_id: user.id, notify_marketing: on }).await?;

    Ok(())
}

/// `$user->delete()`: the soft delete alone.
pub async fn soft_delete(user: &mut User) -> laravel::Result<()> {
    update!(user {
        deleted_at: laravel::now().timestamp()
    })
    .await
}

pub async fn draft() -> laravel::Result<Newsletter> {
    Newsletter::factory().create().await
}

/// `NewsletterRecipient::factory()->sent()->create()`, with its newsletter and reader.
pub async fn tracked_recipient() -> laravel::Result<NewsletterRecipient> {
    NewsletterRecipient::factory().sent().create().await
}

pub async fn fresh_recipient(id: Uuid) -> laravel::Result<NewsletterRecipient> {
    Ok(NewsletterRecipient::find(id).await?.expect("the recipient row"))
}

pub async fn fresh_newsletter(id: Uuid) -> laravel::Result<Newsletter> {
    Ok(Newsletter::find(id).await?.expect("the newsletter"))
}
