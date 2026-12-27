//! `CategorizationSchemaTest.php`: what a transaction records about how it was categorized, and the
//! origin of a rule.

use app::enums::{CategorySource, RuleOrigin};
use app::models::{AutomationRule, Transaction, User};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;

#[laravel::test]
async fn it_hides_the_categorizing_rule_id_from_serialization_but_exposes_the_source(
    _app: Application,
) -> laravel::Result<()> {
    let transaction = create!(Transaction::factory() {
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.5".parse::<Decimal>()?),
    })
    .await?;

    let json = serde_json::to_value(&transaction)?;

    assert!(json.get("category_source").is_some());
    assert!(json.get("ai_confidence").is_some());
    assert!(json.get("categorized_by_rule_id").is_none());

    Ok(())
}

#[laravel::test]
async fn it_defaults_rule_origin_to_user_and_supports_the_ai_state_and_scope(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let user_rule = create!(AutomationRule::factory() { user_id: user.id }).await?;
    let ai_rule = create!(AutomationRule::factory().ai() { user_id: user.id }).await?;

    let fresh = |id| async move {
        AutomationRule::find(id)
            .await
            .map(|rule| rule.expect("the rule").origin)
    };
    assert_eq!(fresh(user_rule.id).await?, RuleOrigin::User);
    assert_eq!(fresh(ai_rule.id).await?, RuleOrigin::Ai);

    let ai_rules = AutomationRule::query()
        .filter(AutomationRule::of_origin(RuleOrigin::Ai))
        .get()
        .await?;
    assert_eq!(ai_rules.iter().map(|rule| rule.id).collect::<Vec<_>>(), [ai_rule.id]);

    Ok(())
}

#[laravel::test]
async fn it_reports_ai_categorized_only_for_a_direct_ai_label(_app: Application) -> laravel::Result<()> {
    for (source, ai_categorized) in [(CategorySource::Ai, true), (CategorySource::Manual, false)] {
        let transaction = create!(Transaction::factory() { category_source: Some(source) }).await?;

        assert_eq!(transaction.ai_categorized(), ai_categorized, "{source:?}");
    }

    Ok(())
}

#[laravel::test]
async fn it_reports_ai_categorized_only_when_the_categorizing_rule_is_ai_origin(
    _app: Application,
) -> laravel::Result<()> {
    for ai_origin in [true, false] {
        let user = User::factory().create().await?;
        let rule = if ai_origin {
            create!(AutomationRule::factory().ai() { user_id: user.id }).await?
        } else {
            create!(AutomationRule::factory() { user_id: user.id }).await?
        };
        let transaction = create!(Transaction::factory() {
            user_id: user.id,
            category_source: Some(CategorySource::Rule),
            categorized_by_rule_id: Some(rule.id),
        })
        .await?;

        let transaction = Transaction::query()
            .filter(Transaction::id.eq(transaction.id))
            .with(Transaction::categorized_by_rule)
            .first()
            .await?
            .expect("the transaction");

        assert_eq!(transaction.ai_categorized(), ai_origin, "AI-origin rule: {ai_origin}");
    }

    Ok(())
}
