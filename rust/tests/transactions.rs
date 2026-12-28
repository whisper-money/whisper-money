//! `App\Models\Transaction`, its categories and labels, and the automation rules and suggestions
//! that act on them.

use app::enums::{
    AccountType, CategoryCashflowDirection, CategoryType, LabelSource, RuleOrigin, SuggestionRunStatus,
    TransactionSource,
};
use app::models::concerns::SoftDeletes;
use app::models::{
    Account, AutomationRule, Category, CategoryCorrection, Label, RuleSuggestion, SavedFilter, Space, SuggestionRun,
    Transaction, User,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::date;

fn keys(json: &serde_json::Value) -> Vec<&str> {
    json.as_object().unwrap().keys().map(String::as_str).collect()
}

async fn side_transaction(
    user: &User,
    account: &Account,
    category: Option<&Category>,
    amount: i64,
) -> laravel::Result<Transaction> {
    let mut transaction = create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: category.map(|category| category.id),
        amount,
    })
    .await?;
    transaction.load(Transaction::category).await?;

    Ok(transaction)
}

async fn category_of(user: &User, kind: CategoryType) -> laravel::Result<Category> {
    create!(Category::factory() { user_id: user.id, r#type: kind }).await
}

#[laravel::test]
async fn transactions_in_an_income_category_are_income_side_whatever_the_sign(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let income = category_of(&user, CategoryType::Income).await?;

    let positive = side_transaction(&user, &account, Some(&income), 10_000).await?;
    let reversal = side_transaction(&user, &account, Some(&income), -2_000).await?;

    assert!(positive.is_income_side());
    assert!(!positive.is_expense_side());
    assert!(reversal.is_income_side());

    Ok(())
}

#[laravel::test]
async fn transactions_in_an_expense_category_are_expense_side_whatever_the_sign(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let expense = category_of(&user, CategoryType::Expense).await?;

    let spend = side_transaction(&user, &account, Some(&expense), -5_000).await?;
    let refund = side_transaction(&user, &account, Some(&expense), 1_500).await?;

    assert!(spend.is_expense_side());
    assert!(!spend.is_income_side());
    assert!(refund.is_expense_side());

    let expense_side = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::expense_side())
        .count()
        .await?;
    assert_eq!(expense_side, 2);

    Ok(())
}

#[laravel::test]
async fn uncategorized_inflows_are_income_side_and_outflows_expense_side(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;

    let inflow = side_transaction(&user, &account, None, 7_000).await?;
    let outflow = side_transaction(&user, &account, None, -3_000).await?;

    assert!(inflow.is_income_side());
    assert!(!inflow.is_expense_side());
    assert!(outflow.is_expense_side());
    assert!(!outflow.is_income_side());

    let expense_side = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::expense_side())
        .pluck(Transaction::id)
        .await?;
    assert_eq!(expense_side, [outflow.id]);

    Ok(())
}

#[laravel::test]
async fn transfer_savings_and_investment_categories_are_neither_side(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;

    for kind in [CategoryType::Transfer, CategoryType::Savings, CategoryType::Investment] {
        let category = category_of(&user, kind).await?;
        let transaction = side_transaction(&user, &account, Some(&category), -5_000).await?;

        assert!(!transaction.is_income_side());
        assert!(!transaction.is_expense_side());
    }

    Ok(())
}

#[laravel::test]
async fn set_aside_legs_are_savings_rows_on_set_aside_accounts(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let savings_account = Account::factory()
        .of_type(AccountType::Savings)
        .for_(Account::user, &user)
        .create()
        .await?;
    let checking = Account::factory()
        .of_type(AccountType::Checking)
        .for_(Account::user, &user)
        .create()
        .await?;
    let savings = category_of(&user, CategoryType::Savings).await?;

    let mut on_savings = side_transaction(&user, &savings_account, Some(&savings), 5_000).await?;
    let mut on_checking = side_transaction(&user, &checking, Some(&savings), -5_000).await?;
    on_savings.load(Transaction::account).await?;
    on_checking.load(Transaction::account).await?;

    assert!(on_savings.is_set_aside_account_leg());
    assert!(!on_checking.is_set_aside_account_leg());

    Ok(())
}

#[laravel::test]
async fn moving_a_bank_transaction_keeps_the_date_the_bank_gave_it(_app: Application) -> laravel::Result<()> {
    let mut transaction = create!(Transaction::factory().enable_banking() {
        transaction_date: date(2026, 8, 27),
    })
    .await?;

    update!(transaction {
        transaction_date: date(2026, 9, 1)
    })
    .await?;
    assert_eq!(transaction.source_date, Some(date(2026, 8, 27)));

    update!(transaction {
        transaction_date: date(2026, 9, 5)
    })
    .await?;
    transaction.refresh().await?;
    assert_eq!(transaction.transaction_date, date(2026, 9, 5));
    assert_eq!(transaction.source_date, Some(date(2026, 8, 27)));

    Ok(())
}

#[laravel::test]
async fn a_manually_created_transaction_records_no_original_date(_app: Application) -> laravel::Result<()> {
    let mut transaction = create!(Transaction::factory() { transaction_date: date(2026, 8, 27) }).await?;
    assert_eq!(transaction.source, TransactionSource::ManuallyCreated);

    update!(transaction {
        transaction_date: date(2026, 9, 1)
    })
    .await?;
    transaction.refresh().await?;
    assert_eq!(transaction.source_date, None);

    Ok(())
}

#[laravel::test]
async fn transactions_live_in_their_accounts_space(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    user.refresh().await?;
    let shared = Space::factory().for_(Space::owner, &user).create().await?;
    let account = create!(Account::factory() { user_id: user.id, space_id: shared.id }).await?;

    let in_account_space = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;
    assert_eq!(in_account_space.space_id, Some(shared.id));

    let category = create!(Category::factory() { user_id: user.id }).await?;
    assert_eq!(category.space_id, user.current_space_id);
    assert!(category.space_id.is_some());

    Ok(())
}

#[laravel::test]
async fn transactions_serialize_as_the_frontend_reads_them(_app: Application) -> laravel::Result<()> {
    let created = create!(Transaction::factory().enable_banking() {
        transaction_date: date(2026, 3, 4),
        ai_confidence: "0.850".parse::<laravel::numeric::Decimal>()?,
    })
    .await?;
    let mut transaction = Transaction::find(created.id).await?.unwrap();
    let json = serde_json::to_value(&transaction)?;

    assert_eq!(
        keys(&json),
        [
            "id",
            "user_id",
            "account_id",
            "split_parent_id",
            "category_id",
            "category_source",
            "ai_confidence",
            "ai_suggested_category_id",
            "ai_suggested_category_at",
            "description",
            "source_description",
            "transaction_date",
            "source_date",
            "amount",
            "ownership_percentage",
            "currency_code",
            "notes",
            "source",
            "creditor_name",
            "debtor_name",
            "created_at",
            "updated_at",
        ]
    );
    assert_eq!(json["transaction_date"], "2026-03-04");
    assert_eq!(json["source"], "enablebanking");
    assert_eq!(json["ai_confidence"], 0.85);

    transaction.load(Transaction::category).await?;
    let json = serde_json::to_value(&transaction)?;
    assert_eq!(
        keys(&json["category"]),
        ["id", "name", "icon", "color", "type", "cashflow_direction", "parent_id"]
    );

    Ok(())
}

#[laravel::test]
async fn estimates_carry_the_estimate_label_even_once_deleted(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let estimate = Label::factory().estimate().for_(Label::user, &user).create().await?;
    let other = Label::factory().for_(Label::user, &user).create().await?;
    let estimated = create!(Transaction::factory() { user_id: user.id }).await?;
    let labelled = create!(Transaction::factory() { user_id: user.id }).await?;
    estimated.attach_labels([estimate.id]).await?;
    labelled.attach_labels([other.id]).await?;

    let mut deleted = estimate.clone();
    update!(deleted {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    let of_user = || Transaction::query().filter(Transaction::user_id.eq(user.id));
    assert_eq!(
        of_user()
            .filter(Transaction::estimates())
            .pluck(Transaction::id)
            .await?,
        [estimated.id]
    );
    assert_eq!(
        of_user()
            .filter(Transaction::without_estimates())
            .pluck(Transaction::id)
            .await?,
        [labelled.id]
    );

    assert!(estimated.label_ids().await?.is_empty());
    assert_eq!(labelled.label_ids().await?, [other.id]);
    assert_eq!(estimate.source, LabelSource::Estimate);

    Ok(())
}

#[laravel::test]
async fn transaction_dates_filter_inclusively(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    for day in [1, 15, 31] {
        create!(Transaction::factory() { user_id: user.id, transaction_date: date(2026, 1, day) }).await?;
    }

    let count = |from, to| {
        Transaction::query()
            .filter(Transaction::user_id.eq(user.id) & Transaction::transaction_date_within(from, to))
            .count()
    };
    assert_eq!(count(Some(date(2026, 1, 15)), Some(date(2026, 1, 31))).await?, 2);
    assert_eq!(count(None, Some(date(2026, 1, 15))).await?, 2);
    assert_eq!(count(None, None).await?, 3);

    Ok(())
}

#[laravel::test]
async fn a_generated_rule_title_is_cut_to_fit_the_column(_app: Application) -> laravel::Result<()> {
    let mut rule = create!(AutomationRule::factory() {
        title: "a".repeat(AutomationRule::MAX_TITLE_LENGTH + 50),
    })
    .await?;
    rule.refresh().await?;
    assert_eq!(rule.title.chars().count(), AutomationRule::MAX_TITLE_LENGTH);

    update!(rule {
        title: "é".repeat(AutomationRule::MAX_TITLE_LENGTH + 1)
    })
    .await?;
    rule.refresh().await?;
    assert_eq!(rule.title.chars().count(), AutomationRule::MAX_TITLE_LENGTH);

    Ok(())
}

#[laravel::test]
async fn syncing_rule_labels_moves_the_rule_and_skips_archived_ones(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let mut rule = AutomationRule::factory()
        .ai()
        .for_(AutomationRule::user, &user)
        .create()
        .await?;
    let active = Label::factory().for_(Label::user, &user).create().await?;
    let archived = Label::factory().archived().for_(Label::user, &user).create().await?;

    update!(rule {
        updated_at: laravel::now().timestamp() - laravel::time::SignedDuration::from_hours(1)
    })
    .await?;
    let before = rule.updated_at;
    rule.sync_labels(&[active.id, archived.id]).await?;
    assert!(rule.updated_at > before);
    assert_eq!(rule.origin, RuleOrigin::Ai);

    let mut ids = rule.label_ids().await?;
    ids.sort();
    let mut expected = vec![active.id, archived.id];
    expected.sort();
    assert_eq!(ids, expected);
    assert_eq!(rule.assignable_label_ids().await?, [active.id]);

    rule.sync_labels(&[archived.id]).await?;
    assert_eq!(rule.label_ids().await?, [archived.id]);
    assert!(rule.assignable_label_ids().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn child_categories_inherit_their_parents_owner_and_type(_app: Application) -> laravel::Result<()> {
    let parent = create!(Category::factory() {
        r#type: CategoryType::Savings,
        cashflow_direction: CategoryCashflowDirection::Outflow,
    })
    .await?;
    let child = Category::factory().child_of(&parent).create().await?;

    assert!(parent.is_root());
    assert!(!child.is_root());
    assert_eq!(child.user_id, parent.user_id);
    assert_eq!(child.r#type, CategoryType::Savings);
    assert_eq!(child.cashflow_direction, CategoryCashflowDirection::Outflow);
    assert_eq!(
        CategoryType::Savings.default_cashflow_direction(),
        CategoryCashflowDirection::Outflow
    );
    assert_eq!(
        CategoryType::Transfer.default_cashflow_direction(),
        CategoryCashflowDirection::Hidden
    );

    let mut trashed = child.clone();
    update!(trashed {
        deleted_at: laravel::now().timestamp()
    })
    .await?;
    assert!(trashed.is_deleted());
    assert!(parent.children().get().await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn rule_suggestions_group_by_the_category_they_target(_app: Application) -> laravel::Result<()> {
    let existing = RuleSuggestion::factory().create().await?;
    assert!(!existing.proposes_new_category());
    assert!(existing.category_group_key().starts_with("new::"));

    let new = RuleSuggestion::factory()
        .proposes_new_category("  Pet Care ", "outflow")
        .create()
        .await?;
    assert!(new.proposes_new_category());
    assert_eq!(new.category_group_key(), "new:outflow:pet care");

    let category = Category::factory().create().await?;
    let mut targeted = new.clone();
    update!(targeted {
        proposed_category_id: category.id
    })
    .await?;
    assert_eq!(targeted.category_group_key(), format!("cat:{}", category.id));

    let run = SuggestionRun::find(new.suggestion_run_id).await?.unwrap();
    assert_eq!(run.status, SuggestionRunStatus::Completed);
    assert!(run.status.counts_toward_throttle());
    let failed = SuggestionRun::factory().failed().create().await?;
    assert!(failed.status.is_finished());
    assert!(!SuggestionRunStatus::Processing.is_finished());
    assert_eq!(failed.error.as_deref(), Some("Generation failed."));

    Ok(())
}

#[laravel::test]
async fn corrections_and_saved_filters_serialize_with_the_expected_keys(_app: Application) -> laravel::Result<()> {
    let correction = CategoryCorrection::factory().create().await?;
    let json = serde_json::to_value(CategoryCorrection::find(correction.id).await?.unwrap())?;
    assert!(json["confidence"].is_f64());
    assert_eq!(json["source"], "ai");

    let filter = SavedFilter::factory().create().await?;
    let json = serde_json::to_value(SavedFilter::find(filter.id).await?.unwrap())?;
    assert_eq!(keys(&json), ["id", "name", "filters", "analysis_days", "analysis_mode"]);
    assert!(filter.space_id.is_some());

    Ok(())
}

#[laravel::test]
async fn split_siblings_load_onto_the_parts_only(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let original = create!(Transaction::factory() { user_id: user.id, amount: -10_000_i64 }).await?;
    let first = create!(Transaction::factory() {
        user_id: user.id,
        account_id: original.account_id,
        split_parent_id: original.id,
        amount: -4_000_i64,
    })
    .await?;
    let second = create!(Transaction::factory() {
        user_id: user.id,
        account_id: original.account_id,
        split_parent_id: original.id,
        amount: -6_000_i64,
    })
    .await?;
    let standalone = create!(Transaction::factory() { user_id: user.id }).await?;

    let mut rows = vec![standalone.clone(), first.clone(), second.clone()];
    Transaction::load_split_siblings(&mut rows).await?;

    assert_eq!(
        rows.iter().map(|row| row.id).collect::<Vec<_>>(),
        [standalone.id, first.id, second.id]
    );
    assert!(rows[0].split_siblings.try_loaded().is_none());
    for part in &rows[1..] {
        let mut siblings: Vec<_> = part.split_siblings.iter().map(|row| row.id).collect();
        siblings.sort();
        let mut expected = vec![first.id, second.id];
        expected.sort();
        assert_eq!(siblings, expected);
    }

    let mut unsplit = standalone.clone();
    unsplit.load(Transaction::split_siblings).await?;
    assert!(unsplit.split_siblings.is_empty());

    Ok(())
}

#[laravel::test]
async fn syncing_rule_labels_detaches_links_to_deleted_labels(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let mut rule = AutomationRule::factory()
        .for_(AutomationRule::user, &user)
        .create()
        .await?;
    let kept = Label::factory().for_(Label::user, &user).create().await?;
    let mut gone = Label::factory().for_(Label::user, &user).create().await?;
    rule.sync_labels(&[kept.id, gone.id]).await?;
    update!(gone {
        deleted_at: laravel::now().timestamp()
    })
    .await?;

    rule.sync_labels(&[kept.id]).await?;

    let links = laravel::db::table("automation_rule_labels")
        .filter(laravel::db::col("automation_rule_id").eq(rule.id))
        .count()
        .await?;
    assert_eq!(links, 1);

    Ok(())
}

#[laravel::test]
async fn labels_and_rules_serialize_as_the_frontend_reads_them(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let label = Label::factory().for_(Label::user, &user).create().await?;
    let transaction = create!(Transaction::factory() { user_id: user.id }).await?;
    transaction.attach_labels([label.id]).await?;
    let mut rule = AutomationRule::factory()
        .for_(AutomationRule::user, &user)
        .create()
        .await?;
    rule.sync_labels(&[label.id]).await?;

    let label_keys = [
        "id",
        "user_id",
        "name",
        "color",
        "source",
        "archived_at",
        "created_at",
        "updated_at",
        "deleted_at",
    ];
    let mut transaction = Transaction::find(transaction.id).await?.unwrap();
    transaction.load(Transaction::labels).await?;
    let json = serde_json::to_value(&transaction)?;
    assert_eq!(keys(&json["labels"][0]), label_keys);

    let mut rule = AutomationRule::find(rule.id).await?.unwrap();
    rule.load(AutomationRule::labels).await?;
    let json = serde_json::to_value(&rule)?;
    assert_eq!(
        keys(&json),
        [
            "id",
            "user_id",
            "title",
            "priority",
            "origin",
            "rules_json",
            "action_category_id",
            "action_note",
            "deleted_at",
            "created_at",
            "updated_at",
            "labels",
        ]
    );
    assert_eq!(keys(&json["labels"][0]), label_keys);
    assert_eq!(json["origin"], "user");

    Ok(())
}

/// The labels are read in batches of 200: every row gets its own, whichever batch it is in.
#[laravel::test]
async fn a_long_list_gets_the_labels_of_every_row(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let account = create!(Account::factory() { user_id: user.id }).await?;
    let label = create!(Label::factory() { user_id: user.id }).await?;
    let mut transactions = Vec::new();
    for _ in 0..201 {
        transactions.push(side_transaction(&user, &account, None, -100).await?);
    }
    for at in [0, 199, 200] {
        transactions[at].attach_labels([label.id]).await?;
    }

    Transaction::load_labels(&mut transactions).await?;

    let labelled: Vec<usize> = (0..201).filter(|at| !transactions[*at].labels.is_empty()).collect();
    assert_eq!(labelled, [0, 199, 200]);

    Ok(())
}
