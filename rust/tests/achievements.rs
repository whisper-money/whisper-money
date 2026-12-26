//! `App\Models\Achievement` and `App\Models\UserActiveDay`.

use app::models::{Achievement, User, UserActiveDay};
use laravel::db::{self, values};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use laravel::time::civil::date;

fn keys(json: &serde_json::Value) -> Vec<&str> {
    json.as_object().unwrap().keys().map(String::as_str).collect()
}

#[laravel::test]
async fn achievements_serialize_without_their_space(_app: Application) -> laravel::Result<()> {
    let created = Achievement::factory().key("savings_rate.1").create().await?;
    db::table("achievements")
        .filter(db::col("id").eq(created.id))
        .update(values! { percent: "12.50" })
        .await?;
    let achievement = Achievement::find(created.id).await?.unwrap();

    assert!(achievement.space_id.is_some());
    assert_eq!(achievement.achieved_on.day(), 1);
    assert_eq!(achievement.percent, Some("12.50".parse::<Decimal>().unwrap()));

    let json = serde_json::to_value(&achievement)?;
    assert_eq!(
        keys(&json),
        [
            "id",
            "user_id",
            "key",
            "achieved_on",
            "value",
            "percent",
            "currency_code",
            "created_at",
            "updated_at"
        ]
    );
    assert_eq!(json["key"], "savings_rate.1");
    assert_eq!(json["achieved_on"], achievement.achieved_on.to_string());
    assert_eq!(json["value"], 2_590_000);
    assert_eq!(json["percent"], 12.5);
    assert_eq!(json["currency_code"], "EUR");

    Ok(())
}

#[laravel::test]
async fn an_active_day_is_recorded_once_per_utc_day(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    app.travel_to("2026-12-09T23:30:00Z".parse::<laravel::time::Timestamp>().unwrap());

    UserActiveDay::record(&user).await?;
    UserActiveDay::record(&user).await?;
    app.travel(1.hours());
    UserActiveDay::record(&user).await?;

    let days = UserActiveDay::query()
        .filter(UserActiveDay::user_id.eq(user.id))
        .order_by(UserActiveDay::date)
        .get()
        .await?;
    assert_eq!(
        days.iter().map(|day| day.date).collect::<Vec<_>>(),
        [date(2026, 12, 9), date(2026, 12, 10)]
    );
    assert_eq!(serde_json::to_value(&days[0])?["date"], "2026-12-09T00:00:00.000000Z");

    Ok(())
}

#[laravel::test]
async fn the_factory_dates_a_medal_six_months_back_as_carbon_does(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-31T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    assert_eq!(Achievement::factory().create().await?.achieved_on, date(2026, 7, 1));

    app.travel_to("2026-12-15T12:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    assert_eq!(Achievement::factory().create().await?.achieved_on, date(2026, 6, 1));

    Ok(())
}
