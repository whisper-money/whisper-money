//! Newsletters (`tests/Feature/Newsletters`): the copy each reader gets and its open pixel.
//! `cross_check` replays PHP's sends over random newsletters and readers.

#[path = "newsletters/cross_check.rs"]
mod cross_check;
#[path = "newsletters/mail.rs"]
mod mail;
#[path = "newsletters/tracking.rs"]
mod tracking;

use app::models::{Newsletter, NewsletterRecipient, User};
use laravel::model::create;
use laravel::str::Uuid;

/// A reader of `locale`.
pub async fn reader(locale: Option<&str>) -> laravel::Result<User> {
    create!(User::factory() { locale: locale.map(str::to_owned) }).await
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
