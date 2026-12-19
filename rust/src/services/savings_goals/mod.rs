//! `App\Services\SavingsGoals\SavingsGoalService`: creating, editing and retiring a savings goal,
//! so every surface creates the label, opens the first month and carries an edited target alike.

pub mod monthly;
pub mod notifier;
pub mod periods;

use laravel::db::{self, col};
use laravel::model::{ModelList, create, update};
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use self::periods::Targets;
use crate::enums::{AccountType, LabelSource, MonthlyTargetType, RuleOrigin, SavingsGoalKind};
use crate::http::handlers::translate;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, AutomationRule, Label, SavingsGoal, Space, Transaction, User};
use crate::services::automation_rules::applier;
use crate::services::automation_rules::json_logic::lowercase;
use crate::space_resolver::owned_in_space;

/// The colour every goal's label gets (`LabelColor::Emerald`).
const LABEL_COLOR: &str = "emerald";

/// A monthly goal's target: a fixed amount, or a share of income in percent.
#[derive(Clone, Debug)]
pub struct MonthlyTarget {
    pub kind: MonthlyTargetType,
    pub amount: Option<i64>,
    pub rate: Option<Decimal>,
}

impl MonthlyTarget {
    /// Only the value its type uses is kept (`monthlyTarget`).
    #[must_use]
    pub fn normalized(self) -> Self {
        match self.kind {
            MonthlyTargetType::Amount => Self { rate: None, ..self },
            MonthlyTargetType::IncomeRate => Self { amount: None, ..self },
        }
    }
}

/// A new goal, validated.
pub struct NewGoal {
    pub name: String,
    pub kind: SavingsGoalKind,
    pub target_amount: i64,
    pub initial_amount: i64,
    pub target_date: Option<Date>,
    pub monthly_target: Option<MonthlyTarget>,
    pub notify_on_month_end_reminder: Option<bool>,
    /// A savings account of the goal's space whose incoming transfers count.
    pub auto_tag_account: Option<Account>,
    pub count_current_balance: bool,
}

/// An edit, validated: only what was sent changes.
#[derive(Default)]
pub struct GoalChanges {
    pub name: Option<String>,
    pub target_amount: Option<i64>,
    pub initial_amount: Option<i64>,
    pub target_date: Option<Option<Date>>,
    pub monthly_target: Option<MonthlyTarget>,
    pub notify_on_month_end_reminder: Option<bool>,
}

/// Creates a goal in `space` with its label and, given an account, its auto-tag rule
/// (`createFromInput`). A monthly goal opens its first month, and its rule also picks up the
/// transfers already made since then; a one-off goal counts the account from now on, its balance
/// today as already saved when asked for.
///
/// # Errors
///
/// Fails when the database can't be read or written.
pub async fn create_from_input(user: &User, space: &Space, input: NewGoal) -> laravel::Result<SavingsGoal> {
    db::transaction(async |_| {
        let label = create!(Label {
            user_id: user.id,
            space_id: Some(space.id),
            name: &input.name,
            color: LABEL_COLOR,
            source: LabelSource::SavingsGoal,
        })
        .await?;

        let mut goal = if input.kind == SavingsGoalKind::Monthly {
            let target = input
                .monthly_target
                .clone()
                .map(MonthlyTarget::normalized)
                .or_abort(422)?;
            create!(SavingsGoal {
                user_id: user.id,
                space_id: Some(space.id),
                label_id: Some(label.id),
                name: &input.name,
                kind: SavingsGoalKind::Monthly,
                target_amount: 0,
                initial_amount: 0,
                target_date: None::<Date>,
                monthly_target_type: Some(target.kind),
                monthly_target_amount: target.amount,
                monthly_target_rate: target.rate,
                notify_on_month_end_reminder: input
                    .notify_on_month_end_reminder
                    .unwrap_or_else(|| user.wants_savings_goal_reminders_by_default()),
            })
            .await?
        } else {
            let initial_amount = match &input.auto_tag_account {
                Some(account) if input.count_current_balance && counts_in_goal_currency(user, account) => {
                    account.current_balance().await?
                }
                _ => input.initial_amount,
            };
            create!(SavingsGoal {
                user_id: user.id,
                space_id: Some(space.id),
                label_id: Some(label.id),
                name: &input.name,
                target_amount: input.target_amount,
                initial_amount: initial_amount,
                target_date: input.target_date,
            })
            .await?
        };
        std::slice::from_mut(&mut goal).load(SavingsGoal::user).await?;

        let monthly = goal.is_monthly();
        if monthly {
            periods::open_period(&mut Targets::default(), &goal, goal.owner_today()).await?;
        }
        if let Some(account) = &input.auto_tag_account {
            create_auto_tag_rule(&mut goal, account, monthly).await?;
        }

        Ok(goal)
    })
    .await
}

/// Changes how a one-off goal counts what is saved: follows `account` from now on, or with none
/// only the transactions tagged by hand (`changeCounting`). The previous account's rule goes; what
/// it tagged stays. With `count_balance`, saved becomes the account's balance today, without
/// counting twice what the goal already tagged.
///
/// # Errors
///
/// Fails when the database can't be read or written.
pub async fn change_counting(
    goal: &mut SavingsGoal,
    account: Option<Account>,
    count_balance: bool,
) -> laravel::Result<()> {
    db::transaction(async |_| {
        if goal.auto_tag_account_id != account.as_ref().map(|account| account.id) {
            retire_auto_tag_rule(goal).await?;
            if let Some(account) = &account {
                create_auto_tag_rule(goal, account, false).await?;
            }
        }

        if let Some(account) = account.filter(|account| count_balance && counts_in_goal_currency(&goal.user, account)) {
            let tagged = goal.saved_amount_in_cents().await? - goal.initial_amount;
            let balance = account.current_balance().await?;
            update!(goal {
                initial_amount: balance - tagged
            })
            .await?;
        }

        Ok(())
    })
    .await
}

/// Whether the account's balance is in the money the user's goals are kept in.
fn counts_in_goal_currency(user: &User, account: &Account) -> bool {
    account.currency_code == user.currency_code
}

/// The savings accounts of `space` a goal's auto-tag rule can watch, each with its balance today
/// and the running goal it already feeds other than `except` (`autoTagAccounts`).
///
/// # Errors
///
/// Fails when the accounts, the goals or the balances can't be read.
pub async fn auto_tag_accounts(
    user: &User,
    space: &Space,
    except: Option<&SavingsGoal>,
) -> laravel::Result<Vec<Value>> {
    let mut feeding = SavingsGoal::user_id.eq(user.id)
        & SavingsGoal::not_deleted()
        & SavingsGoal::not_archived()
        & SavingsGoal::auto_tag_account_id.is_not_null();
    if let Some(except) = except {
        feeding &= SavingsGoal::id.ne(except.id);
    }
    let used_by: Vec<SavingsGoal> = SavingsGoal::query().filter(feeding).get().await?;

    let mut accounts = Account::query()
        .filter(
            owned_in_space::<Account>(user, space)
                & Account::r#type.eq(AccountType::Savings)
                & Account::archived_at.is_null()
                & Account::not_deleted(),
        )
        .order_by(Account::name)
        .get()
        .await?;
    accounts.load(Account::bank).await?;

    let mut listed = Vec::with_capacity(accounts.len());
    for account in &accounts {
        // The last goal read wins, as PHP's `pluck('name', 'auto_tag_account_id')` keys them.
        let used_by = used_by
            .iter()
            .rev()
            .find(|goal| goal.auto_tag_account_id == Some(account.id))
            .map(|goal| goal.name.clone());
        listed.push(json!({
            "id": account.id,
            "name": account.name,
            "bank": account.bank.as_ref().map(|bank| json!({ "name": bank.name })),
            "balance": account.current_balance().await?,
            "currency_code": account.currency_code,
            "used_by": used_by,
        }));
    }

    Ok(listed)
}

/// Edits a goal (`update`). A monthly goal's new target applies to the month in progress only.
/// Only what differs is written, the goal and its label alike, as Eloquent's dirty check does: an
/// edit that changes nothing leaves `updated_at` alone.
///
/// # Errors
///
/// Fails when the database can't be read or written.
pub async fn update(goal: &mut SavingsGoal, changes: GoalChanges) -> laravel::Result<()> {
    db::transaction(async |_| {
        let monthly = goal.is_monthly();
        let target = changes
            .monthly_target
            .clone()
            .filter(|_| monthly)
            .map(MonthlyTarget::normalized)
            .filter(|target| {
                goal.monthly_target_type != Some(target.kind)
                    || goal.monthly_target_amount != target.amount
                    || goal.monthly_target_rate != target.rate
            });
        let target_changed = target.is_some();
        let name = changes.name.clone().filter(|name| *name != goal.name);
        let (notify, target_amount, initial_amount, target_date) = if monthly {
            let notify = changes
                .notify_on_month_end_reminder
                .filter(|notify| *notify != goal.notify_on_month_end_reminder);
            (notify, None, None, None)
        } else {
            (
                None,
                changes.target_amount.filter(|amount| *amount != goal.target_amount),
                changes.initial_amount.filter(|amount| *amount != goal.initial_amount),
                changes.target_date.filter(|date| *date != goal.target_date),
            )
        };

        let dirty = name.is_some()
            || notify.is_some()
            || target.is_some()
            || target_amount.is_some()
            || initial_amount.is_some()
            || target_date.is_some();
        if dirty {
            let mut edit = goal.update();
            if let Some(name) = name {
                edit = edit.name(name);
            }
            if let Some(notify) = notify {
                edit = edit.notify_on_month_end_reminder(notify);
            }
            if let Some(target) = target {
                edit = edit
                    .monthly_target_type(Some(target.kind))
                    .monthly_target_amount(target.amount)
                    .monthly_target_rate(target.rate);
            }
            if let Some(amount) = target_amount {
                edit = edit.target_amount(amount);
            }
            if let Some(amount) = initial_amount {
                edit = edit.initial_amount(amount);
            }
            if let Some(date) = target_date {
                edit = edit.target_date(date);
            }
            edit.await?;
        }

        if let (Some(name), Some(label_id)) = (&changes.name, goal.label_id) {
            // Compared here rather than in SQL, whose collation ignores case.
            let label = Label::first_where(Label::id.eq(label_id) & Label::not_deleted()).await?;
            if label.is_some_and(|label| label.name != *name) {
                Label::query()
                    .filter(Label::id.eq(label_id))
                    .update()
                    .name(name.clone())
                    .updated_at(Some(laravel::now().timestamp()))
                    .await?;
            }
        }

        if target_changed {
            periods::sync_current_period(&mut Targets::default(), goal).await?;
        }

        Ok(())
    })
    .await
}

/// Archives the goal, one-way (`archive`): its saved amount is snapshotted, a monthly goal's open
/// months close, and its label goes, all in one transaction.
///
/// # Errors
///
/// Fails when the database can't be read or written.
pub async fn archive(goal: &mut SavingsGoal) -> laravel::Result<()> {
    db::transaction(async |_| {
        let saved = goal.saved_amount_in_cents().await?;
        update!(goal {
            archived_at: Some(laravel::now().timestamp()),
            archived_saved_amount: Some(saved),
        })
        .await?;

        if goal.is_monthly() {
            let mut targets = Targets::default();
            periods::advance(&mut targets, goal).await?;
            periods::close_open_periods(&mut targets, goal, None).await?;
        }

        retire_label(goal).await
    })
    .await
}

/// Deletes the goal with its label and its bell notices (`delete`).
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn delete(goal: &mut SavingsGoal) -> laravel::Result<()> {
    db::transaction(async |_| {
        retire_label(goal).await?;
        let goal_id = goal.id.to_string();
        db::table("notifications")
            .filter(
                col("notifiable_type").eq("App\\Models\\User")
                    & col("notifiable_id").eq(goal.user_id)
                    & col("type").eq("App\\Notifications\\MonthlySavingsGoalClosed")
                    & db::raw!("json_unquote(json_extract(data, '$.\"savings_goal_id\"')) = {goal_id}"),
            )
            .delete()
            .await?;
        update!(goal {
            deleted_at: Some(laravel::now().timestamp())
        })
        .await
    })
    .await
}

/// Soft-deletes the goal's label and takes it off every rule of the user's (`retireLabel`).
async fn retire_label(goal: &SavingsGoal) -> laravel::Result<()> {
    let Some(label_id) = goal.label_id else {
        return Ok(());
    };

    let rule_ids: Vec<Uuid> = db::table("automation_rule_labels")
        .filter(col("label_id").eq(label_id))
        .pluck("automation_rule_id")
        .await?;
    let rules = AutomationRule::query()
        .filter(
            AutomationRule::id.is_in(rule_ids)
                & AutomationRule::user_id.eq(goal.user_id)
                & AutomationRule::not_deleted(),
        )
        .get()
        .await?;
    for rule in rules {
        take_label_off_rule(rule, label_id).await?;
    }

    let now = laravel::now().timestamp();
    Label::query()
        .filter(Label::id.eq(label_id) & Label::not_deleted())
        .update()
        .deleted_at(Some(now))
        .updated_at(Some(now))
        .await?;

    Ok(())
}

/// Stops following the goal's savings account: its rule no longer tags the goal, and goes if that
/// was all it did (`retireAutoTagRule`).
async fn retire_auto_tag_rule(goal: &mut SavingsGoal) -> laravel::Result<()> {
    if let (Some(rule_id), Some(label_id)) = (goal.auto_tag_rule_id, goal.label_id) {
        let rule = AutomationRule::query()
            .filter(AutomationRule::id.eq(rule_id) & AutomationRule::not_deleted())
            .first()
            .await?;
        if let Some(rule) = rule {
            take_label_off_rule(rule, label_id).await?;
        }
    }

    update!(goal {
        auto_tag_account_id: None::<Uuid>,
        auto_tag_rule_id: None::<Uuid>,
    })
    .await
}

/// Takes the label off the rule (an edit of the rule, which moves its `updated_at`), and deletes
/// the rule when tagging with it was all it did (`takeLabelOffRule`).
async fn take_label_off_rule(mut rule: AutomationRule, label_id: Uuid) -> laravel::Result<()> {
    let live_labels = rule.labels().get().await?.len();
    db::table("automation_rule_labels")
        .filter(col("automation_rule_id").eq(rule.id) & col("label_id").eq(label_id))
        .delete()
        .await?;

    let blank_note = rule.action_note.as_deref().is_none_or(|note| note.trim().is_empty());
    let now = laravel::now().timestamp();
    if live_labels == 1 && rule.action_category_id.is_none() && blank_note {
        update!(rule {
            deleted_at: Some(now),
            updated_at: Some(now),
        })
        .await
    } else {
        update!(rule { updated_at: Some(now) }).await
    }
}

/// Tags every transfer that lands in `account` with the goal's label from now on, with a rule
/// placed last in the user's order (`createAutoTagRule`). The bank's name is matched too, so a
/// same-named account elsewhere is left alone. With `include_this_month`, a monthly goal's rule
/// also tags the transfers already in since its first month that no other goal counts.
async fn create_auto_tag_rule(
    goal: &mut SavingsGoal,
    account: &Account,
    include_this_month: bool,
) -> laravel::Result<()> {
    let bank = account.bank().first().await?;
    let last_priority: Option<i32> = AutomationRule::query()
        .filter(AutomationRule::user_id.eq(goal.user_id) & AutomationRule::not_deleted())
        .max(AutomationRule::priority)
        .await?;
    let mut conditions = vec![json!({ "==": [{ "var": "account_name" }, lowercase(account.name.trim())] })];
    if let Some(bank) = &bank {
        conditions.push(json!({ "==": [{ "var": "bank_name" }, lowercase(&bank.name)] }));
    }
    conditions.push(json!({ ">": [{ "var": "amount" }, 0] }));

    let title = translate("Contributions to :goal").replace(":goal", &goal.name);
    let mut rule = create!(AutomationRule {
        user_id: goal.user_id,
        space_id: goal.space_id,
        title: title,
        priority: last_priority.unwrap_or(0) + 1,
        origin: RuleOrigin::User,
        rules_json: json!({ "and": conditions }),
    })
    .await?;
    let label_id = goal.label_id.or_abort(500)?;
    rule.sync_labels(&[label_id]).await?;
    update!(goal {
        auto_tag_account_id: Some(account.id),
        auto_tag_rule_id: Some(rule.id),
    })
    .await?;

    if !include_this_month {
        return Ok(());
    }

    // A transfer already counting for another goal stays with it.
    let mut existing = Transaction::query()
        .filter(
            Transaction::account_id.eq(account.id)
                & Transaction::amount.gt(0)
                & Transaction::transaction_date.ge(goal.created_month())
                & Transaction::not_deleted(),
        )
        .doesnt_have_where(Transaction::labels, Label::source.eq(LabelSource::SavingsGoal))
        .with((
            Transaction::account.with(Account::bank),
            Transaction::category,
            Transaction::labels,
        ))
        .get()
        .await?;
    let rule = applier::loaded(rule).await?;
    existing.retain(|transaction| rule.matches(transaction));
    applier::apply_rule_actions_to_transactions(&existing, &rule, false).await?;

    Ok(())
}

/// The account a goal may count from, when it is one of the caller's in the goal's space.
///
/// # Errors
///
/// Fails when the account can't be read.
pub async fn owned_account(user: &User, space: &Space, account_id: Option<Uuid>) -> laravel::Result<Option<Account>> {
    let Some(account_id) = account_id else {
        return Ok(None);
    };

    Account::query()
        .filter(owned_in_space::<Account>(user, space) & Account::id.eq(account_id) & Account::not_deleted())
        .first()
        .await
}
