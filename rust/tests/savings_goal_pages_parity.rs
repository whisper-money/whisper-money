//! A savings goal's page against PHP: the pages `fixtures/savings-goal-pages-by-php.php` got for
//! random users, asked for again over the same rows.

use app::models::User;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value};

use crate::support::{first_difference, replay, whole_floats_as_integers};

const PROPS: [&str; 4] = ["savingsGoal", "transactions", "stats", "monthly"];

/// The props with the rows of a day in one order: the query leaves it open, and the parts of a
/// split share their day.
fn settled(mut props: Value) -> Value {
    whole_floats_as_integers(&mut props);
    if let Some(rows) = props["transactions"].as_array_mut() {
        assert!(rows.is_sorted_by_key(|row| row["transaction_date"].to_string()));
        rows.sort_by_key(|row| (row["transaction_date"].to_string(), row["id"].to_string()));
    }

    props
}

#[laravel::test]
async fn savings_goal_pages_carry_what_php_sends(app: Application) -> laravel::Result<()> {
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/savings-goal-pages-by-php.json"))?;
    let (mut compared, mut parts) = (0, 0);
    let mut mismatches = Vec::new();

    for (index, world) in worlds.iter().enumerate() {
        app.travel_to(world["at"].as_str().expect("at").parse::<Timestamp>()?);
        replay(&world["sql"]).await?;
        let user_id: laravel::str::Uuid = world["user"].as_str().expect("user").parse()?;
        let user = User::find_or_fail(user_id).await?;

        for page in world["pages"].as_array().expect("pages") {
            let goal = page["goal"].as_str().expect("goal");
            let response = app.get(format!("/savings-goals/{goal}")).acting_as(&user).await;
            response.assert_ok();
            let answer = response.assert_inertia();
            let mut props = Map::new();
            for prop in PROPS {
                answer.satisfies(prop, |value: Value| {
                    props.insert(prop.to_owned(), value);
                    true
                });
            }
            compared += 1;
            let rows = page["props"]["transactions"].as_array().expect("transactions");
            parts += rows.iter().filter(|row| row.get("split_siblings").is_some()).count();
            if let Some(difference) = first_difference("", &settled(props.into()), &settled(page["props"].clone())) {
                mismatches.push(format!(
                    "#{index} {goal}: {}",
                    difference.chars().take(500).collect::<String>()
                ));
            }
        }
    }

    assert_eq!(compared, 240);
    assert!(parts > 200, "only {parts} parts of splits");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(20).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
