//! Newsletters (`tests/Feature/Newsletters`): who gets one, its trip from draft to sent, the copy
//! each reader gets and its open pixel, the two commands and the admin pages. `cross_check`
//! replays PHP's copies over random newsletters and readers, `send_cross_check` its fan-out and
//! sends over random audiences.

#[path = "newsletters/admin_delivery.rs"]
mod admin_delivery;
#[path = "newsletters/admin_pages.rs"]
mod admin_pages;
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

use app::config::accounts::Accounts;
use app::models::{Newsletter, NewsletterRecipient, User, UserSetting};
use laravel::foundation::ApplicationBuilder;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const ADMIN_EMAIL: &str = "admin@whisper.test";

/// `config(['app.admin_email' => 'admin@whisper.test'])`.
pub fn admin_app() -> Application {
    admin_app_with(|builder| builder)
}

/// [`admin_app`], with more changes to its builder.
pub fn admin_app_with(more: impl FnOnce(ApplicationBuilder) -> ApplicationBuilder) -> Application {
    more(app::testing::configure().with_config(|config, _| {
        config.section_mut::<Accounts>().admin_emails = vec![ADMIN_EMAIL.to_owned()];
    }))
    .create()
}

/// The admin `ADMIN_EMAIL` names, Ada.
pub async fn admin() -> laravel::Result<User> {
    create!(User::factory() { email: ADMIN_EMAIL, name: "Ada" }).await
}

/// `input` as an HTML form sends it: `null` as an empty field, which the middleware reads back
/// as `null`.
pub fn form(input: &Value) -> Vec<(String, String)> {
    input
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| {
            let text = match value {
                Value::Null => String::new(),
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            (key.clone(), text)
        })
        .collect()
}

/// A draft as the editor sends it (`newsletterInput()`), with `overrides` on top.
pub fn newsletter_input(overrides: Value) -> Value {
    let mut input = json!({
        "subject_es": "Novedades",
        "subject_en": "News",
        "preheader_es": "Lo nuevo",
        "preheader_en": "What is new",
        "body_es": "Hola {name},\n\nAlgo **nuevo**.",
        "body_en": "Hi {name},\n\nSomething **new**.",
        "sender": "victor",
    });
    if let (Some(input), Some(overrides)) = (input.as_object_mut(), overrides.as_object()) {
        input.extend(overrides.clone());
    }

    input
}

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
