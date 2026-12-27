//! The rules learned from AI categorizations and from their corrections: ported from
//! `tests/Feature/Ai/AiRuleLearnerTest.php`, `CategoryOverrideHandlerTest.php` and
//! `CategorizationOverrideRouteTest.php`.

use crate::support::QueryLog;
use crate::support::logs::Logs;
use app::enums::{CategoryCashflowDirection, CategorySource, CategoryType, RuleOrigin};
use app::models::concerns::SoftDeletes;
use app::models::{AutomationRule, Category, CategoryCorrection, Transaction, User};
use app::services::ai::categorization::CategorizationOutcome;
use app::services::ai::override_handler::CategoryOverrideHandler;
use app::services::ai::rule_learner::RuleLearner;
use app::services::automation_rules::AutomationRuleService;
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn expense_category(user: &User) -> laravel::Result<Category> {
    create!(Category::factory() {
        user_id: user.id,
        r#type: CategoryType::Expense,
        cashflow_direction: CategoryCashflowDirection::Outflow,
    })
    .await
}

async fn merchant_transaction(user: &User, creditor: &str) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: user.id,
        category_id: None::<Uuid>,
        amount: -4300,
        creditor_name: Some(creditor.to_owned()),
        description: format!("{creditor} compra"),
    })
    .await
}

/// A transaction without a merchant, parked in a category so the over-broad guard (which counts
/// uncategorized rows) stays out of the way.
async fn described(user: &User, category: &Category, description: &str) -> laravel::Result<Transaction> {
    create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(category.id),
        creditor_name: None::<String>,
        debtor_name: None::<String>,
        description,
    })
    .await
}

fn outcome(transaction: Transaction, category: &Category, confidence: f64, unambiguous: bool) -> CategorizationOutcome {
    CategorizationOutcome {
        transaction,
        category_id: category.id,
        confidence,
        merchant_unambiguous: unambiguous,
        applied: true,
    }
}

async fn learn(user: &User, category: &Category, creditor: &str) -> laravel::Result<AutomationRule> {
    let mut outcome = outcome(merchant_transaction(user, creditor).await?, category, 0.95, true);

    Ok(RuleLearner::default()
        .learn(&mut outcome)
        .await?
        .expect("a rule is learned"))
}

async fn fresh(transaction: &Transaction) -> laravel::Result<Transaction> {
    Ok(Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .first()
        .await?
        .expect("the transaction is there"))
}

async fn rule(id: Uuid) -> laravel::Result<Option<AutomationRule>> {
    AutomationRule::query()
        .filter(AutomationRule::id.eq(id) & AutomationRule::not_deleted())
        .first()
        .await
}

async fn rules_json(id: Uuid) -> laravel::Result<Value> {
    Ok(rule(id).await?.expect("the rule is there").rules_json)
}

/// A new transaction from the merchant, run through the user's rules.
async fn matched(user: &User, creditor: &str) -> laravel::Result<Transaction> {
    let mut transaction = merchant_transaction(user, creditor).await?;
    AutomationRuleService::default()
        .apply_rules(&mut transaction, true)
        .await?;

    fresh(&transaction).await
}

async fn corrections() -> laravel::Result<u64> {
    CategoryCorrection::query().count().await
}

fn merchant_rule(field: &str, token: &str) -> Value {
    json!({ "==": [{ "var": field }, token] })
}

#[laravel::test]
async fn creates_an_ai_owned_rule_at_the_lowest_priority_and_links_the_transaction(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    create!(AutomationRule::factory() { user_id: user.id, priority: 5 }).await?;
    let transaction = merchant_transaction(&user, "Mercadona").await?;

    let mut learned = outcome(transaction.clone(), &category, 0.95, true);
    let rule = RuleLearner::default().learn(&mut learned).await?.expect("a rule");

    assert_eq!(rule.origin, RuleOrigin::Ai);
    assert_eq!(rule.action_category_id, Some(category.id));
    assert_eq!(rule.priority, 6);
    assert_eq!(rule.rules_json, merchant_rule("creditor_name", "mercadona"));
    assert_eq!(fresh(&transaction).await?.categorized_by_rule_id, Some(rule.id));

    Ok(())
}

/// How often a learner read the user's descriptions since the last call.
fn corpus_reads(queries: &QueryLog) -> usize {
    queries.take().iter().filter(|sql| sql.contains("source_text")).count()
}

#[laravel::test]
async fn learns_each_correction_of_a_batch_into_the_one_rule(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let target = expense_category(&user).await?;
    let existing = expense_category(&user).await?;
    let first = described(&user, &existing, "Netflix subscription").await?;
    let second = described(&user, &existing, "Spotify premium").await?;

    let queries = QueryLog::start();
    let mut learner = RuleLearner::default();
    let first_rule = learner
        .learn_from_correction(&first, Some(target.id))
        .await?
        .expect("a rule");
    let second_rule = learner
        .learn_from_correction(&second, Some(target.id))
        .await?
        .expect("a rule");

    assert_eq!(corpus_reads(&queries), 1);
    assert_eq!(second_rule.id, first_rule.id);
    assert_eq!(
        rules_json(second_rule.id).await?["or"].as_array().map(Vec::len),
        Some(2)
    );

    Ok(())
}

#[laravel::test]
async fn does_not_learn_a_description_rule_from_a_single_short_token(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let target = expense_category(&user).await?;
    let existing = expense_category(&user).await?;
    let transaction = described(&user, &existing, "suc").await?;

    let learned = RuleLearner::default()
        .learn_from_correction(&transaction, Some(target.id))
        .await?;

    assert!(learned.is_none());

    Ok(())
}

#[laravel::test]
async fn learns_a_description_rule_from_a_merchant_less_transaction(_app: Application) -> laravel::Result<()> {
    let cases = [
        ("netflix", json!({ "in": ["netflix", { "var": "description" }] })),
        (
            "abc def",
            json!({ "and": [
                { "in": ["abc", { "var": "description" }] },
                { "in": ["def", { "var": "description" }] },
            ] }),
        ),
    ];

    for (description, expected) in cases {
        let user = User::factory().create().await?;
        let target = expense_category(&user).await?;
        let existing = expense_category(&user).await?;
        let transaction = described(&user, &existing, description).await?;

        let rule = RuleLearner::default()
            .learn_from_correction(&transaction, Some(target.id))
            .await?
            .expect("a rule");

        assert_eq!(rule.rules_json, expected, "{description}");
    }

    Ok(())
}

#[laravel::test]
async fn appends_a_new_merchant_to_the_existing_ai_rule_for_the_same_category(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;

    let first = learn(&user, &category, "Mercadona").await?;
    let second = learn(&user, &category, "Carrefour").await?;

    assert_eq!(second.id, first.id);
    assert_eq!(
        AutomationRule::query()
            .filter(AutomationRule::user_id.eq(user.id))
            .count()
            .await?,
        1
    );
    assert_eq!(
        rules_json(second.id).await?,
        json!({ "or": [merchant_rule("creditor_name", "mercadona"), merchant_rule("creditor_name", "carrefour")] })
    );
    assert_eq!(second.title, "Mercadona, Carrefour → ".to_owned() + &category.name);

    Ok(())
}

#[laravel::test]
async fn does_not_duplicate_a_merchant_already_on_the_rule(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;

    learn(&user, &category, "Mercadona").await?;
    let rule = learn(&user, &category, "mercadona").await?;

    assert_eq!(rules_json(rule.id).await?, merchant_rule("creditor_name", "mercadona"));

    Ok(())
}

#[laravel::test]
async fn learns_a_rule_that_categorizes_a_future_transaction_from_the_same_merchant(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    learn(&user, &category, "Mercadona").await?;

    let future = matched(&user, "Mercadona").await?;

    assert_eq!(future.category_id, Some(category.id));

    Ok(())
}

#[laravel::test]
async fn does_not_learn_an_ambiguous_merchant_a_low_confidence_or_no_merchant(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let without_merchant = create!(Transaction::factory() {
        user_id: user.id,
        category_id: None::<Uuid>,
        amount: -1000,
        creditor_name: None::<String>,
        debtor_name: None::<String>,
        description: "card payment 1234",
    })
    .await?;
    let mut learner = RuleLearner::default();

    let mut ambiguous = outcome(merchant_transaction(&user, "Amazon").await?, &category, 0.95, false);
    let mut unsure = outcome(merchant_transaction(&user, "Mercadona").await?, &category, 0.8, true);
    let mut anonymous = outcome(without_merchant, &category, 0.95, true);

    assert!(learner.learn(&mut ambiguous).await?.is_none());
    assert!(learner.learn(&mut unsure).await?.is_none());
    assert!(learner.learn(&mut anonymous).await?.is_none());
    assert_eq!(
        AutomationRule::query()
            .filter(AutomationRule::user_id.eq(user.id))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn never_reuses_a_user_owned_rule_even_for_the_same_category(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let category = expense_category(&user).await?;
    let user_rule = create!(AutomationRule::factory() {
        user_id: user.id,
        action_category_id: Some(category.id),
    })
    .await?;

    let ai_rule = learn(&user, &category, "Mercadona").await?;

    assert_ne!(ai_rule.id, user_rule.id);
    assert_eq!(ai_rule.origin, RuleOrigin::Ai);

    Ok(())
}

#[laravel::test]
async fn keeps_the_generated_title_within_the_column_when_the_bank_stuffs_the_statement_line_into_the_merchant(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let target = create!(Category::factory() {
        user_id: user.id,
        name: "Hobbies y otras actividades de ocio",
        r#type: CategoryType::Expense,
        cashflow_direction: CategoryCashflowDirection::Outflow,
    })
    .await?;
    let existing = expense_category(&user).await?;
    let statement_lines = [
        "15/06 12/06 Pago Con Tarjeta En Discos, Libros, Fotos Y Pc's -59,00 189,27 | 4940197152806468 Classpass* Monthly",
        "01/06 31/05 Pago Con Tarjeta En Restaurantes Y Cafeterias -9,00 1.819,59 | 4940197152806468 Dirty Castelldefels Castelldefelses",
    ];
    let mut learner = RuleLearner::default();
    let mut rule = None;

    for line in statement_lines {
        let transaction = create!(Transaction::factory() {
            user_id: user.id,
            category_id: Some(existing.id),
            creditor_name: Some(line.to_owned()),
        })
        .await?;
        rule = learner.learn_from_correction(&transaction, Some(target.id)).await?;
    }
    let rule = rule.expect("a rule");

    assert!(rule.title.chars().count() < AutomationRule::MAX_TITLE_LENGTH);
    assert_eq!(
        rule.title,
        "15/06 12/06 Pago Con Tarjeta En Discos,…, 01/06 31/05 Pago Con Tarjeta En Restaura… → Hobbies y otras actividades de ocio"
    );
    assert_eq!(rule.rules_json["or"].as_array().map(Vec::len), Some(2));

    Ok(())
}

#[laravel::test]
async fn logs_a_correction_and_deletes_the_ai_rule_when_its_only_merchant_is_corrected(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let from = expense_category(&user).await?;
    let to = expense_category(&user).await?;
    let ai_rule = learn(&user, &from, "Mercadona").await?;
    let matched = matched(&user, "Mercadona").await?;

    assert_eq!(matched.category_source, Some(CategorySource::Rule));
    assert_eq!(matched.categorized_by_rule_id, Some(ai_rule.id));

    CategoryOverrideHandler::default().record(&matched, Some(to.id)).await?;

    let correction = CategoryCorrection::query().first().await?.expect("a correction");
    assert_eq!(correction.from_category_id, Some(from.id));
    assert_eq!(correction.to_category_id, Some(to.id));
    assert_eq!(correction.source, CategorySource::Rule);
    assert!(rule(ai_rule.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn drops_only_the_corrected_merchant_from_a_multi_merchant_ai_rule(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let from = expense_category(&user).await?;
    let to = expense_category(&user).await?;
    learn(&user, &from, "Mercadona").await?;
    let ai_rule = learn(&user, &from, "Carrefour").await?;
    let matched = matched(&user, "Mercadona").await?;

    CategoryOverrideHandler::default().record(&matched, Some(to.id)).await?;

    assert_eq!(
        rules_json(ai_rule.id).await?,
        merchant_rule("creditor_name", "carrefour")
    );
    assert_eq!(corrections().await?, 1);

    Ok(())
}

#[laravel::test]
async fn logs_a_correction_for_a_direct_ai_label_without_any_rule(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let from = expense_category(&user).await?;
    let to = expense_category(&user).await?;
    let transaction = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(from.id),
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.91".parse::<Decimal>()?),
    })
    .await?;

    CategoryOverrideHandler::default()
        .record(&transaction, Some(to.id))
        .await?;

    let correction = CategoryCorrection::query().first().await?.expect("a correction");
    assert_eq!(correction.source, CategorySource::Ai);
    assert_eq!(correction.confidence, Some("0.91".parse::<Decimal>()?));

    Ok(())
}

#[laravel::test]
async fn ignores_corrections_to_a_user_rule_a_manual_category_or_the_same_category(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let from = expense_category(&user).await?;
    let to = expense_category(&user).await?;
    let user_rule = create!(AutomationRule::factory() {
        user_id: user.id,
        action_category_id: Some(from.id),
    })
    .await?;
    let by_user_rule = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(from.id),
        category_source: Some(CategorySource::Rule),
        categorized_by_rule_id: Some(user_rule.id),
    })
    .await?;
    let manual = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(from.id),
        category_source: Some(CategorySource::Manual),
    })
    .await?;
    let unchanged = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(from.id),
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.9".parse::<Decimal>()?),
    })
    .await?;
    let mut handler = CategoryOverrideHandler::default();

    handler.record(&by_user_rule, Some(to.id)).await?;
    handler.record(&manual, Some(to.id)).await?;
    handler.record(&unchanged, Some(from.id)).await?;

    assert_eq!(corrections().await?, 0);
    assert!(rule(user_rule.id).await?.is_some());

    Ok(())
}

#[laravel::test]
async fn learns_a_forward_rule_from_an_ai_correction_so_the_next_merchant_transaction_skips_ai(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let wrong = expense_category(&user).await?;
    let right = expense_category(&user).await?;
    learn(&user, &wrong, "Mercadona").await?;
    let matched = matched(&user, "Mercadona").await?;

    let learned = CategoryOverrideHandler::default()
        .record(&matched, Some(right.id))
        .await?
        .expect("a rule");

    assert_eq!(learned.origin, RuleOrigin::Correction);
    assert_eq!(learned.action_category_id, Some(right.id));
    assert_eq!(learned.rules_json, merchant_rule("creditor_name", "mercadona"));

    let next = self::matched(&user, "Mercadona").await?;
    assert_eq!(next.category_id, Some(right.id));
    assert_eq!(next.category_source, Some(CategorySource::Rule));
    assert_eq!(next.categorized_by_rule_id, Some(learned.id));

    Ok(())
}

#[laravel::test]
async fn learns_a_description_rule_when_there_is_no_merchant_key(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let to = expense_category(&user).await?;
    let transaction = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(expense_category(&user).await?.id),
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.9".parse::<Decimal>()?),
        creditor_name: None::<String>,
        debtor_name: None::<String>,
        description: "Netflix subscription",
    })
    .await?;

    let learned = CategoryOverrideHandler::default()
        .record(&transaction, Some(to.id))
        .await?
        .expect("a rule");

    assert_eq!(learned.origin, RuleOrigin::Correction);
    assert_eq!(
        learned.rules_json,
        json!({ "and": [
            { "in": ["netflix", { "var": "description" }] },
            { "in": ["subscription", { "var": "description" }] },
        ] })
    );

    let mut next = create!(Transaction::factory() {
        user_id: user.id,
        category_id: None::<Uuid>,
        creditor_name: None::<String>,
        debtor_name: None::<String>,
        description: "NETFLIX SUBSCRIPTION 12,99",
    })
    .await?;
    AutomationRuleService::default().apply_rules(&mut next, true).await?;
    assert_eq!(fresh(&next).await?.category_id, Some(to.id));

    Ok(())
}

fn app_with_a_narrow_overbroad_bar() -> Application {
    app::testing::configure()
        .with_env("AI_SUGGESTIONS_OVERBROAD_FRACTION", "0.1")
        .create()
}

#[laravel::test(app = app_with_a_narrow_overbroad_bar)]
async fn does_not_learn_an_over_broad_description_rule(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let to = expense_category(&user).await?;
    for _ in 0..5 {
        create!(Transaction::factory() {
            user_id: user.id,
            category_id: None::<Uuid>,
            creditor_name: None::<String>,
            debtor_name: None::<String>,
            description: "Generic payment note",
        })
        .await?;
    }
    let transaction = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(expense_category(&user).await?.id),
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.9".parse::<Decimal>()?),
        creditor_name: None::<String>,
        debtor_name: None::<String>,
        description: "Generic payment note",
    })
    .await?;

    let learned = CategoryOverrideHandler::default()
        .record(&transaction, Some(to.id))
        .await?;

    assert!(learned.is_none());
    assert_eq!(
        AutomationRule::query()
            .filter(AutomationRule::of_origin(RuleOrigin::Correction))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn moves_a_merchant_key_to_the_new_category_when_the_user_changes_their_mind(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let first = expense_category(&user).await?;
    let second = expense_category(&user).await?;
    learn(&user, &expense_category(&user).await?, "Mercadona").await?;
    let matched = matched(&user, "Mercadona").await?;
    let first_rule = CategoryOverrideHandler::default()
        .record(&matched, Some(first.id))
        .await?
        .expect("a rule");

    let later = self::matched(&user, "Mercadona").await?;
    assert_eq!(later.categorized_by_rule_id, Some(first_rule.id));

    let second_rule = CategoryOverrideHandler::default()
        .record(&later, Some(second.id))
        .await?
        .expect("a rule");

    assert_eq!(second_rule.action_category_id, Some(second.id));
    assert_eq!(second_rule.rules_json, merchant_rule("creditor_name", "mercadona"));
    assert!(rule(first_rule.id).await?.is_none());
    assert_eq!(corrections().await?, 1);

    Ok(())
}

#[laravel::test]
async fn out_ranks_an_ai_rule_when_a_direct_ai_label_is_corrected_for_the_same_merchant(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let wrong = expense_category(&user).await?;
    let right = expense_category(&user).await?;
    let ai_rule = learn(&user, &wrong, "Mercadona").await?;
    let mut direct = merchant_transaction(&user, "Mercadona").await?;
    update!(&mut direct {
        category_id: Some(wrong.id),
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.8".parse::<Decimal>()?),
    })
    .await?;

    CategoryOverrideHandler::default()
        .record(&direct, Some(right.id))
        .await?;

    assert_eq!(matched(&user, "Mercadona").await?.category_id, Some(right.id));
    assert!(rule(ai_rule.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn self_heals_but_learns_nothing_when_correcting_to_uncategorized(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    learn(&user, &expense_category(&user).await?, "Mercadona").await?;
    let matched = matched(&user, "Mercadona").await?;
    let ai_rule_id = matched.categorized_by_rule_id.expect("a rule labeled it");

    let learned = CategoryOverrideHandler::default().record(&matched, None).await?;

    assert!(learned.is_none());
    assert!(rule(ai_rule_id).await?.is_none());
    assert_eq!(
        AutomationRule::query()
            .filter(AutomationRule::of_origin(RuleOrigin::Correction))
            .count()
            .await?,
        0
    );

    Ok(())
}

#[laravel::test]
async fn learns_a_debtor_name_rule_or_a_bare_contains_clause(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let to = expense_category(&user).await?;
    let from_debtor = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(expense_category(&user).await?.id),
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.9".parse::<Decimal>()?),
        creditor_name: None::<String>,
        debtor_name: Some("Juan Perez".to_owned()),
        description: "Bizum recibido",
    })
    .await?;
    let single_token = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(expense_category(&user).await?.id),
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.9".parse::<Decimal>()?),
        creditor_name: None::<String>,
        debtor_name: None::<String>,
        description: "Spotify",
    })
    .await?;

    let by_debtor = CategoryOverrideHandler::default()
        .record(&from_debtor, Some(to.id))
        .await?
        .expect("a rule");
    let by_token = CategoryOverrideHandler::default()
        .record(&single_token, Some(to.id))
        .await?
        .expect("a rule");

    assert_eq!(by_debtor.rules_json, merchant_rule("debtor_name", "juan perez"));
    assert_eq!(
        rules_json(by_token.id).await?,
        json!({ "or": [
            merchant_rule("debtor_name", "juan perez"),
            { "in": ["spotify", { "var": "description" }] },
        ] })
    );

    Ok(())
}

#[laravel::test]
async fn self_heals_and_logs_a_correction_when_the_user_overrides_an_ai_category_via_the_update_route(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let from = expense_category(&user).await?;
    let to = expense_category(&user).await?;
    let ai_rule = learn(&user, &from, "Mercadona").await?;
    let matched = matched(&user, "Mercadona").await?;

    app.patch(format!("/transactions/{}", matched.id))
        .acting_as(&user)
        .json(json!({ "category_id": to.id }))
        .await
        .assert_ok()
        .assert_json_path("learned_rule.category_id", to.id.to_string())
        .assert_json_path("learned_rule.title", format!("Mercadona → {}", to.name));

    let transaction = fresh(&matched).await?;
    assert_eq!(transaction.category_id, Some(to.id));
    assert_eq!(transaction.category_source, Some(CategorySource::Manual));
    assert_eq!(transaction.categorized_by_rule_id, None);
    assert_eq!(transaction.ai_confidence, None);
    assert_eq!(
        CategoryCorrection::query()
            .filter(CategoryCorrection::transaction_id.eq(matched.id))
            .count()
            .await?,
        1
    );
    assert!(rule(ai_rule.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn a_bulk_correction_learns_from_every_row(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let from = expense_category(&user).await?;
    let to = expense_category(&user).await?;
    learn(&user, &from, "Mercadona").await?;
    let first = matched(&user, "Mercadona").await?;
    let second = create!(Transaction::factory() {
        user_id: user.id,
        category_id: Some(from.id),
        category_source: Some(CategorySource::Ai),
        ai_confidence: Some("0.9".parse::<Decimal>()?),
        creditor_name: Some("Carrefour".to_owned()),
    })
    .await?;

    app.patch("/transactions/bulk")
        .acting_as(&user)
        .json(json!({ "transaction_ids": [first.id, second.id], "category_id": to.id }))
        .await
        .assert_ok();

    assert_eq!(corrections().await?, 2);
    let learned = AutomationRule::query()
        .filter(AutomationRule::of_origin(RuleOrigin::Correction) & AutomationRule::not_deleted())
        .first()
        .await?
        .expect("a correction rule");
    assert_eq!(
        learned.rules_json,
        json!({ "or": [merchant_rule("creditor_name", "mercadona"), merchant_rule("creditor_name", "carrefour")] })
    );

    Ok(())
}

#[laravel::test]
async fn it_still_applies_the_correction_when_learning_blows_up(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let mut transaction = merchant_transaction(&user, "Mercadona").await?;
    update!(transaction {
        category_source: Some(CategorySource::Ai),
    })
    .await?;
    // A target the database turns away: recording the correction fails mid-learning.
    let missing_category = laravel::str::uuid();
    let logs = Logs::capture();

    let rule = CategoryOverrideHandler::default()
        .record(&transaction, Some(missing_category))
        .await?;

    assert!(rule.is_none());
    assert_eq!(logs.reported().len(), 1, "{:?}", logs.reported());
    assert_eq!(corrections().await?, 0);

    Ok(())
}

/// PHP's container hands out a new learner each time, so the descriptions one memoized never
/// reach the next request.
#[laravel::test]
async fn each_request_loads_the_descriptions_again(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;
    let target = expense_category(&user).await?;
    let existing = expense_category(&user).await?;
    let queries = QueryLog::start();

    for description in ["Netflix subscription", "Spotify premium"] {
        let mut transaction = described(&user, &existing, description).await?;
        update!(transaction {
            category_source: Some(CategorySource::Ai)
        })
        .await?;
        app.patch(format!("/transactions/{}", transaction.id))
            .acting_as(&user)
            .json(json!({ "category_id": target.id }))
            .await
            .assert_ok();
        assert_eq!(corpus_reads(&queries), 1, "{description}");
    }

    Ok(())
}
