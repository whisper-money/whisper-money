//! The model policies of `app/Policies`, ported from `tests/Feature/RealEstateDetailPolicyTest.php`
//! and checked against the PHP policies' rules.

use app::enums::AccountType;
use app::models::{
    Account, AccountPolicy, Budget, BudgetPolicy, Category, CategoryPolicy, Dashboard, DashboardPolicy,
    RealEstateDetail, RealEstateDetailPolicy, SavingsGoal, SavingsGoalPolicy, User, WidgetDefinition,
    WidgetDefinitionPolicy,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_account_owner_may_view_update_and_delete_the_property_details(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let account = create!(Account::factory().of_type(AccountType::RealEstate) { user_id: owner.id }).await?;
    let detail = create!(RealEstateDetail::factory() { account_id: account.id }).await?;

    assert!(owner.can(RealEstateDetailPolicy::view, &detail).await?);
    assert!(owner.can(RealEstateDetailPolicy::update, &detail).await?);
    assert!(owner.can(RealEstateDetailPolicy::delete, &detail).await?);

    Ok(())
}

#[laravel::test]
async fn another_user_may_not_view_update_or_delete_the_property_details(_app: Application) -> laravel::Result<()> {
    let detail = RealEstateDetail::factory().create().await?;
    let stranger = User::factory().create().await?;

    assert!(!stranger.can(RealEstateDetailPolicy::view, &detail).await?);
    assert!(!stranger.can(RealEstateDetailPolicy::update, &detail).await?);
    assert!(!stranger.can(RealEstateDetailPolicy::delete, &detail).await?);

    Ok(())
}

#[laravel::test]
async fn owned_rows_are_updated_and_deleted_only_by_their_owner(_app: Application) -> laravel::Result<()> {
    let category = Category::factory().create().await?;
    let owner = User::find(category.user_id).await?.unwrap();
    let stranger = User::factory().create().await?;

    assert!(owner.can(CategoryPolicy::update, &category).await?);
    assert!(owner.can(CategoryPolicy::delete, &category).await?);
    assert!(!stranger.can(CategoryPolicy::update, &category).await?);
    assert!(!stranger.can(CategoryPolicy::delete, &category).await?);

    // `HandlesUserOwnership` refuses everything else, even to the owner.
    assert!(!owner.can(CategoryPolicy::view, &category).await?);
    assert!(!owner.can(CategoryPolicy::view_any, ()).await?);
    assert!(!owner.can(CategoryPolicy::create, ()).await?);
    assert!(!owner.can(CategoryPolicy::restore, &category).await?);
    assert!(!owner.can(CategoryPolicy::force_delete, &category).await?);

    Ok(())
}

#[laravel::test]
async fn an_account_is_viewed_by_its_owner_alone(_app: Application) -> laravel::Result<()> {
    let account = Account::factory().create().await?;
    let owner = User::find(account.user_id).await?.unwrap();
    let stranger = User::factory().create().await?;

    assert!(owner.can(AccountPolicy::view, &account).await?);
    assert!(!stranger.can(AccountPolicy::view, &account).await?);
    assert!(!owner.can(AccountPolicy::create, ()).await?);

    Ok(())
}

#[laravel::test]
async fn dashboards_are_built_on_the_plan_and_cleaned_up_without_it(_app: Application) -> laravel::Result<()> {
    let dashboard = Dashboard::factory().create().await?;
    let owner = User::find(dashboard.user_id).await?.unwrap();
    let stranger = User::factory().create().await?;

    // Subscriptions off: every user has the plan.
    assert!(owner.can(DashboardPolicy::create, ()).await?);
    assert!(owner.can(DashboardPolicy::update, &dashboard).await?);
    assert!(owner.can(DashboardPolicy::read_widget_data, &dashboard).await?);
    assert!(!stranger.can(DashboardPolicy::view, &dashboard).await?);
    assert!(!stranger.can(DashboardPolicy::update, &dashboard).await?);
    assert!(!stranger.can(DashboardPolicy::delete, &dashboard).await?);

    Ok(())
}

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

#[laravel::test(app = app_with_subscriptions)]
async fn off_the_plan_a_dashboard_opens_but_cannot_be_changed(_app: Application) -> laravel::Result<()> {
    let dashboard = Dashboard::factory().create().await?;
    let owner = User::find(dashboard.user_id).await?.unwrap();

    let refusal = owner.authorize(DashboardPolicy::update, &dashboard).await.unwrap_err();
    assert_eq!(refusal.status(), 403);
    assert!(
        refusal
            .to_string()
            .contains("Custom dashboards are part of the Standard plan.")
    );
    assert!(owner.can(DashboardPolicy::view, &dashboard).await?);
    assert!(owner.can(DashboardPolicy::delete, &dashboard).await?);
    assert!(owner.can(DashboardPolicy::remove_widget, &dashboard).await?);

    let subscriber = User::factory().subscribed("active").create().await?;
    assert!(subscriber.can(DashboardPolicy::create, ()).await?);

    Ok(())
}

#[laravel::test(app = app_with_subscriptions)]
async fn a_paused_subscriber_is_off_the_plan(_app: Application) -> laravel::Result<()> {
    let subscriber = User::factory().subscribed("active").create().await?;
    let mut subscription = subscriber.subscriptions().first().await?.unwrap();
    let started = laravel::now().timestamp() - laravel::time::SignedDuration::from_hours(1);
    update!(subscription {
        pause_starts_at: started
    })
    .await?;

    assert!(!subscriber.has_pro_plan().await?);

    Ok(())
}

#[laravel::test]
async fn someone_elses_widget_does_not_exist(_app: Application) -> laravel::Result<()> {
    let widget = WidgetDefinition::factory().create().await?;
    let owner = User::find(widget.user_id).await?.unwrap();
    let stranger = User::factory().create().await?;

    assert!(owner.can(WidgetDefinitionPolicy::update, &widget).await?);
    assert!(owner.can(WidgetDefinitionPolicy::write_state, &widget).await?);

    let refusal = stranger
        .authorize(WidgetDefinitionPolicy::read_data, &widget)
        .await
        .unwrap_err();
    assert_eq!(refusal.status(), 404);

    Ok(())
}

#[laravel::test]
async fn an_archived_budget_or_goal_is_read_only_to_its_owner(_app: Application) -> laravel::Result<()> {
    let budget = Budget::factory().create().await?;
    let owner = User::find(budget.user_id).await?.unwrap();
    let stranger = User::factory().create().await?;

    assert!(owner.can(BudgetPolicy::update, &budget).await?);
    assert!(owner.can(BudgetPolicy::archive, &budget).await?);
    assert!(!stranger.can(BudgetPolicy::view, &budget).await?);
    assert!(stranger.can(BudgetPolicy::view_any, ()).await?);
    assert!(stranger.can(BudgetPolicy::create, ()).await?);

    let archived = Budget::factory().archived().create().await?;
    let owner = User::find(archived.user_id).await?.unwrap();
    assert!(!owner.can(BudgetPolicy::update, &archived).await?);
    assert!(!owner.can(BudgetPolicy::archive, &archived).await?);
    assert!(owner.can(BudgetPolicy::delete, &archived).await?);

    let goal = SavingsGoal::factory().archived(1_000).create().await?;
    let owner = User::find(goal.user_id).await?.unwrap();
    assert!(owner.can(SavingsGoalPolicy::view, &goal).await?);
    assert!(!owner.can(SavingsGoalPolicy::update, &goal).await?);
    assert!(owner.can(SavingsGoalPolicy::restore, &goal).await?);

    Ok(())
}
