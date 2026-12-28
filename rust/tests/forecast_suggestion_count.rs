//! How many new yearly suggestions there are (`ForecastSuggestionCount`), cached in the table PHP
//! shares.

use app::models::{Account, User};
use app::services::forecast::suggestions;
use laravel::db::{self, values};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

/// The test application with the cache production uses: PHP's table.
fn shared_cache() -> Application {
    app::testing::configure().with_env("CACHE_STORE", "database").create()
}

async fn user_with_an_account() -> laravel::Result<User> {
    let user = create!(User::factory() {}).await?;
    create!(Account::factory() { user_id: user.id }).await?;

    Ok(user)
}

#[laravel::test(app = shared_cache)]
async fn a_legacy_cached_count_reads_as_a_miss_and_is_worked_out_again(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-12T10:00:00Z".parse::<Timestamp>()?);
    let mut user = user_with_an_account().await?;
    let space_id = user.active_space().await?.id;
    let key = format!("forecast:new-yearly-suggestions:{}:{space_id}", user.id);
    db::table("cache")
        .insert(values! { key: key.as_str(), value: "i:3;", expiration: 2_000_000_000_i64 })
        .await?;

    assert_eq!(suggestions::count(&user, space_id).await?, 0);
    assert_eq!(laravel::cache::get::<usize>(&key).await?, Some(0));

    Ok(())
}

#[laravel::test(app = shared_cache)]
async fn a_count_is_cached_until_it_expires(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-12T10:00:00Z".parse::<Timestamp>()?);
    let mut user = user_with_an_account().await?;
    let space_id = user.active_space().await?.id;
    let key = format!("forecast:new-yearly-suggestions:{}:{space_id}", user.id);
    laravel::cache::put(&key, 5_usize, 1.days()).await?;

    assert_eq!(suggestions::count(&user, space_id).await?, 5);

    Ok(())
}
