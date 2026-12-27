//! `/api/v1/automation-rules`: what the PHP suite (`tests/Feature/Api/V1/AutomationRulesTest.php`)
//! can't check against this app.

use app::models::{Account, AutomationRule, Category, PersonalAccessToken, Space, Transaction, User};
use laravel::model::create;
use laravel::prelude::*;
use laravel::testing::prelude::*;
use serde_json::json;

async fn writer(user: &User) -> laravel::Result<String> {
    let abilities = vec!["api:read".to_owned(), "api:write".to_owned()];
    let (_, plain) = PersonalAccessToken::issue(user, "api", abilities, None).await?;

    Ok(format!("Bearer {plain}"))
}

/// The API scopes a rule's matches to the space, while the settings screen matches every
/// transaction of its owner: a grocery in another space is neither previewed nor applied, and the
/// space-scoped match list is cached apart from the settings screen's.
#[laravel::test]
async fn applying_a_rule_only_touches_the_transactions_of_its_space(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let shared = Space::factory().for_(Space::owner, &user).create().await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let personal = create!(Account::factory() { user_id: user.id }).await?;
    let elsewhere = create!(Account::factory() { user_id: user.id, space_id: shared.id }).await?;
    for account in [&personal, &elsewhere] {
        create!(Transaction::factory() {
            user_id: user.id,
            account_id: account.id,
            category_id: None,
            description: "Grocery Store",
        })
        .await?;
    }
    let rule = create!(AutomationRule::factory() {
        user_id: user.id,
        rules_json: json!({ "in": ["grocery", { "var": "description" }] }),
        action_category_id: Some(category.id),
    })
    .await?;
    let bearer = writer(&user).await?;
    let apply = format!("/api/v1/automation-rules/{}/apply", rule.id);

    app.post(&apply)
        .header("authorization", &bearer)
        .await
        .assert_ok()
        .assert_json_path("data.status", json!("preview"))
        .assert_json_path("data.total", json!(1))
        .assert_json_path("data.sample.0.account.id", json!(personal.id));
    app.post(&apply)
        .header("authorization", &bearer)
        .json(json!({ "dry_run": false }))
        .await
        .assert_ok()
        .assert_json_path("data.status", json!("done"))
        .assert_json_path("data.updated", json!(1));

    let categorized: Vec<_> = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::category_id.eq(category.id))
        .pluck(Transaction::account_id)
        .await?;
    assert_eq!(categorized, vec![personal.id]);

    Ok(())
}

/// Blank conditions skip their closure rule, as Laravel skips any non-implicit rule for blank
/// text, so an edit stores them; the rule then shows (and matches) no conditions.
#[laravel::test]
async fn blank_conditions_are_stored_and_shown_as_none(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = create!(Category::factory() { user_id: user.id }).await?;
    let rule = create!(AutomationRule::factory() { user_id: user.id, action_category_id: Some(category.id) }).await?;

    app.patch(format!("/api/v1/automation-rules/{}", rule.id))
        .header("authorization", &writer(&user).await?)
        .json(json!({ "conditions": "  " }))
        .await
        .assert_ok()
        .assert_json_path("data.conditions", json!({}));
    assert_eq!(AutomationRule::find_or_fail(rule.id).await?.rules_json, json!("  "));

    Ok(())
}
