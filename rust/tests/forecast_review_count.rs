//! The cached count of suggestions waiting for an answer, forgotten once the review is answered or
//! the user starts over (the PHP tests check it through their own process's cache).

use app::services::forecast::review_confirmation::{self, Answers};
use app::services::forecast::start_over;
use laravel::cache;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

use app::models::User;

fn key(user: &User, space: impl std::fmt::Display) -> String {
    format!("forecast:new-yearly-suggestions:{}:{space}", user.id)
}

#[laravel::test]
async fn it_forgets_the_count_of_suggestions_waiting_for_an_answer(_app: Application) -> laravel::Result<()> {
    let mut user = create!(User::factory() {}).await?;
    let space_id = user.active_space().await?.id;
    cache::put(&key(&user, space_id), 0, 1.days()).await?;

    start_over::start_over(&user, space_id).await?;

    assert!(cache::get::<i64>(&key(&user, space_id)).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn it_forgets_the_count_once_the_review_is_answered(_app: Application) -> laravel::Result<()> {
    let mut user = create!(User::factory() {}).await?;
    let space_id = user.active_space().await?.id;
    cache::put(&key(&user, space_id), 1, 1.days()).await?;

    let answers = Answers {
        annual: vec![],
        dismissed: vec![],
        manual: vec![],
    };
    review_confirmation::confirm(&user, space_id, &answers).await?;

    assert!(cache::get::<i64>(&key(&user, space_id)).await?.is_none());

    Ok(())
}
