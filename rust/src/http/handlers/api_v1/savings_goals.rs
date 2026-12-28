//! `Api\V1\SavingsGoalController` with `SavingsGoalResource`, `SavingsGoalPresenter` and its form
//! requests (`StoreSavingsGoalRequest`, `UpdateSavingsGoalRequest` and the rules they share with
//! the MCP tools, `SavingsGoalWriteRules`): the caller's own goals in a space, written through
//! [`savings_goals`]. Archiving and deleting a goal happen in the app.

use std::collections::HashMap;

use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::{Date, date};
use laravel::validation::invalid;
use serde_json::{Value, json};

use super::cursor::{self, NEWEST_FIRST};
use super::input::{ApiInput, Rule, Validator, cast_to_string, date_format, formatted_day, int_value};
use super::{Owned, enum_from, enum_value, in_space, owned, sent_ids, space_of};
use crate::enums::{AccountType, MonthlyTargetType, SavingsGoalKind};
use crate::http::handlers::boolean_input;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Account, Label, SavingsGoal, User, model_date};
use crate::rules::strict_day;
use crate::services::savings_goals::{self, GoalChanges, MonthlyTarget, NewGoal, monthly};
use crate::space_resolver::owned_in_space;
use crate::support::money;

pub(crate) const KINDS: [&str; 2] = ["one_off", "monthly"];
pub(crate) const TARGET_TYPES: [&str; 2] = ["amount", "income_rate"];

/// The fields only one kind of goal takes (`SavingsGoalWriteRules::KIND_ONLY_FIELDS`): sent for
/// the other kind, they are refused rather than dropped.
pub(crate) const ONE_OFF_FIELDS: [&str; 3] = ["target_amount", "initial_amount", "target_date"];
pub(crate) const MONTHLY_FIELDS: [&str; 4] = [
    "monthly_target_type",
    "monthly_target_amount",
    "monthly_target_rate",
    "notify_on_month_end_reminder",
];
/// Monthly too, but only a new goal takes it: an edit doesn't know the field.
pub(crate) const AUTO_TAG: &str = "auto_tag_account_id";

/// The caller's goals in the space, newest first, archived ones included.
// @parity route:GET /api/v1/savings-goals
pub async fn index(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let query = SavingsGoal::query().filter(owned_in_space::<SavingsGoal>(&user, &space) & SavingsGoal::not_deleted());
    let (rows, has_more) = cursor::page(&request, "savings_goals", query, NEWEST_FIRST).await?;

    Ok(cursor::answer(shown(&user, rows).await?, has_more))
}

// @parity route:GET /api/v1/savings-goals/{savings_goal}
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    request: Request,
) -> laravel::Result<Json<Value>> {
    let space = space_of(&mut user, &ApiInput::query(&request)).await?;
    let goal = owned(SavingsGoal::query(), &user, &space, &id).await?;

    answer(&user, goal).await
}

/// Creates the goal in the space with its label; a monthly goal opens its first month, and with
/// `auto_tag_account_id` gets the rule that tags the transfers into that savings account.
// @parity route:POST /api/v1/savings-goals
// @parity form-request:App\Http\Requests\Api\V1\StoreSavingsGoalRequest
pub async fn store(Authenticated(mut user): Authenticated<User>, mut request: Request) -> laravel::Result<Response> {
    let input = ApiInput::read(&mut request).await?;
    let kind = sent_kind(&input);
    let name_taken = name_taken(&user, &input, None).await?;

    // The account is looked up in the space inside its rule, so a bad `space` answers alone once
    // an id is sent to look up (`ChecksIdsInSpace`).
    let auto_tag = input.get("auto_tag_account_id");
    let looks_up_account = kind == Some(SavingsGoalKind::Monthly)
        && auto_tag.is_some_and(Value::is_string)
        && !sent_ids(auto_tag).is_empty();
    let space = if looks_up_account {
        Some(space_of(&mut user, &input).await?)
    } else {
        None
    };
    let account = match &space {
        Some(space) => {
            Account::query()
                .filter(
                    owned_in_space::<Account>(&user, space)
                        & Account::not_deleted()
                        & Account::id.is_in(sent_ids(auto_tag)),
                )
                .first()
                .await?
        }
        None => None,
    };
    let accounts: Vec<String> = account
        .iter()
        .map(|account| account.id.to_string().to_lowercase())
        .collect();
    let feed_refusal = match &account {
        Some(account) => {
            feed_refusal(
                account,
                "Pick an account of type savings from GET /api/v1/accounts.",
                "tag contributions to the goal with its label.",
            )
            .await?
        }
        None => None,
    };

    validate_new(&input, kind, &user, name_taken, &accounts, feed_refusal)?;

    let space = match space {
        Some(space) => space,
        None => space_of(&mut user, &input).await?,
    };
    user.load(User::setting).await?;
    let goal = savings_goals::create_from_input(&user, &space, new_goal(&input, kind, account)).await?;
    let Json(body) = answer(&user, fresh(goal.id).await?).await?;

    Ok((StatusCode::CREATED, Json(body)).into_response())
}

/// Changes the fields sent, of the goal's own kind. A new name renames its label; a new monthly
/// target applies from the month in progress on.
// @parity route:PATCH /api/v1/savings-goals/{savings_goal}
// @parity form-request:App\Http\Requests\Api\V1\UpdateSavingsGoalRequest
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(id): Params<String>,
    mut request: Request,
) -> laravel::Result<Json<Value>> {
    let input = ApiInput::read(&mut request).await?;
    let space = space_of(&mut user, &input).await?;
    let mut goal = owned(SavingsGoal::query(), &user, &space, &id).await?;
    if goal.is_archived() {
        invalid!(savings_goal => format!(
            "Savings goal {} is archived and can no longer be changed. Archiving and deleting goals happen in the Whisper Money app.",
            goal.id
        ));
    }
    let name_taken = name_taken(&user, &input, goal.label_id).await?;
    validate_edit(&input, &goal, &user, name_taken)?;

    let changes = goal_changes(&input, &goal);
    std::slice::from_mut(&mut goal).load(SavingsGoal::user).await?;
    savings_goals::update(&mut goal, changes).await?;

    answer(&user, fresh(goal.id).await?).await
}

/// The kind a new goal's input names, when it is a valid one.
pub(crate) fn sent_kind(input: &ApiInput) -> Option<SavingsGoalKind> {
    input.get("kind").and_then(|value| enum_from(&cast_to_string(value)))
}

/// `ValidatesSavingsGoalName`'s `unique` rule: a live label of the user's, in any space, already
/// has the name sent (the goal's own label aside).
pub(crate) async fn name_taken(user: &User, input: &ApiInput, own_label: Option<Uuid>) -> laravel::Result<bool> {
    let Some(name) = input.text("name") else {
        return Ok(false);
    };
    let mut taken = Label::user_id.eq(user.id) & Label::name.eq(name) & Label::not_deleted();
    if let Some(own_label) = own_label {
        taken &= Label::id.ne(own_label);
    }

    Label::query().filter(taken).exists().await
}

/// `SavingsGoalWriteRules::autoTagAccountRefusal`: only a savings account no other running goal
/// already feeds, since rules stop at their first match.
pub(crate) async fn feed_refusal(
    account: &Account,
    pick_hint: &str,
    link_hint: &str,
) -> laravel::Result<Option<String>> {
    if account.r#type != AccountType::Savings {
        return Ok(Some(format!(
            "Account {} is not a savings account. {pick_hint}",
            account.id
        )));
    }
    let Some(owner) = SavingsGoal::auto_tagging_account(account.id, None).await? else {
        return Ok(None);
    };

    Ok(Some(format!(
        "Account {} already feeds the running goal \"{}\" ({}). Pick another savings account, or leave auto_tag_account_id out and {link_hint}",
        account.id, owner.name, owner.id
    )))
}

/// `StoreSavingsGoalRequest`: the rules of the kind sent, or while it isn't a valid one the
/// one-off target's and each other field's type alone, then the unknown fields.
fn validate_new(
    input: &ApiInput,
    kind: Option<SavingsGoalKind>,
    user: &User,
    name_taken: bool,
    accounts: &[String],
    feed_refusal: Option<String>,
) -> laravel::Result<()> {
    let unique = |value: &Value| name_taken.then(|| name_unique_message(kind.is_some(), value));
    let in_space = in_space(accounts, Owned::Accounts.noun());
    let feedable = |_: &Value| feed_refusal.clone();

    let mut validator = Validator::new(input);
    if let Some(kind) = kind {
        other_kind_messages(&mut validator, kind);
    }
    amount_limit_messages(&mut validator, user);
    validator
        .field(
            "name",
            &[Rule::Required, Rule::String, Rule::Max(255), Rule::Exists(&unique)],
        )
        .field("kind", &[Rule::Required, Rule::OneOf(&KINDS)]);
    match kind {
        Some(SavingsGoalKind::Monthly) => validator.field(
            AUTO_TAG,
            &[
                Rule::Nullable,
                Rule::Bail,
                Rule::String,
                Rule::Check(&in_space),
                Rule::Check(&feedable),
            ],
        ),
        Some(SavingsGoalKind::OneOff) => validator.field(AUTO_TAG, &[Rule::Prohibited]),
        None => validator.field(AUTO_TAG, &[Rule::Nullable, Rule::String]),
    };
    match kind {
        Some(SavingsGoalKind::Monthly) => {
            prohibit(&mut validator, &ONE_OFF_FIELDS);
            monthly_target_rules(&mut validator, Rule::Required);
        }
        Some(SavingsGoalKind::OneOff) => {
            one_off_target_rules(&mut validator, true);
            prohibit(&mut validator, &MONTHLY_FIELDS);
        }
        None => {
            one_off_target_rules(&mut validator, true);
            validator
                .field("monthly_target_type", &[Rule::OneOf(&TARGET_TYPES)])
                .field("monthly_target_amount", &[Rule::Nullable, Rule::Integer])
                .field("monthly_target_rate", &[Rule::Nullable, Rule::Numeric])
                .field("notify_on_month_end_reminder", &[Rule::Boolean]);
        }
    }

    let unknown = validator.unknown_field_refusals();
    validator.add_refusals(unknown).finish()
}

/// `UpdateSavingsGoalRequest`: the rules of the goal's kind, then the unknown fields with `kind`
/// refused in their place, saying how to switch.
fn validate_edit(input: &ApiInput, goal: &SavingsGoal, user: &User, name_taken: bool) -> laravel::Result<()> {
    let unique = |value: &Value| name_taken.then(|| name_unique_message(true, value));

    let mut validator = Validator::new(input);
    other_kind_messages(&mut validator, goal.kind);
    amount_limit_messages(&mut validator, user);
    validator.field(
        "name",
        &[
            Rule::Sometimes,
            Rule::Required,
            Rule::String,
            Rule::Max(255),
            Rule::Exists(&unique),
        ],
    );
    if goal.is_monthly() {
        prohibit(&mut validator, &ONE_OFF_FIELDS);
        monthly_target_rules(
            &mut validator,
            Rule::RequiredWith(&["monthly_target_amount", "monthly_target_rate"]),
        );
    } else {
        one_off_target_rules(&mut validator, false);
        prohibit(&mut validator, &MONTHLY_FIELDS);
    }

    let mut refusals = validator.unknown_field_refusals();
    if input.has("kind") {
        refusals.insert(
            "kind".to_owned(),
            "A goal's kind is fixed once created. To switch, create a new goal of the other kind.".to_owned(),
        );
    }
    validator.add_refusals(refusals).finish()
}

/// `ValidatesMonthlySavingsTarget::monthlyTargetRules`, the type `required` on a new goal and
/// `required_with` either value on an edit.
pub(crate) fn monthly_target_rules<'a>(validator: &mut Validator<'a>, type_presence: Rule<'a>) {
    validator
        .field("monthly_target_type", &[type_presence, Rule::OneOf(&TARGET_TYPES)])
        .field(
            "monthly_target_amount",
            &[
                Rule::Nullable,
                Rule::RequiredIf("monthly_target_type", "amount"),
                Rule::Integer,
                Rule::Min(1),
                Rule::Max(SavingsGoal::MAX_AMOUNT),
            ],
        )
        .field(
            "monthly_target_rate",
            &[
                Rule::Nullable,
                Rule::RequiredIf("monthly_target_type", "income_rate"),
                Rule::Numeric,
                Rule::GreaterThan(0),
                Rule::Max(100),
                Rule::Decimal(0, 2),
            ],
        )
        .field("notify_on_month_end_reminder", &[Rule::Sometimes, Rule::Boolean]);
}

/// `ValidatesOneOffSavingsTarget::oneOffTargetRules`: a new goal needs a total and a date ahead;
/// an edit changes only what it sends, and keeps a passed date editable from 1900 on.
pub(crate) fn one_off_target_rules(validator: &mut Validator<'_>, creating: bool) {
    let after_today = date_compare(laravel::now().date(), "after today", |day, today| day > today);
    let from_1900 = date_compare(date(1900, 1, 1), "after or equal to 1900-01-01", |day, floor| {
        day >= floor
    });
    let up_to_2100 = date_compare(date(2100, 1, 1), "before or equal to 2100-01-01", |day, ceiling| {
        day <= ceiling
    });
    let floor: &dyn Fn(&Value) -> Option<String> = if creating { &after_today } else { &from_1900 };
    let (total, saved) = if creating {
        ([Rule::Required, Rule::Required], [Rule::Nullable, Rule::Nullable])
    } else {
        ([Rule::Sometimes, Rule::Required], [Rule::Sometimes, Rule::Required])
    };
    let amount = |presence: [Rule<'static>; 2], min: i64| {
        let [first, second] = presence;
        [
            first,
            second,
            Rule::Integer,
            Rule::Min(min),
            Rule::Max(SavingsGoal::MAX_AMOUNT),
        ]
    };

    validator
        .field("target_amount", &amount(total, 1))
        .field("initial_amount", &amount(saved, 0))
        .field(
            "target_date",
            &[
                Rule::Sometimes,
                Rule::Nullable,
                Rule::Check(&date_format),
                Rule::Check(floor),
                Rule::Check(&up_to_2100),
            ],
        );
}

/// The fields of the other kind, refused when sent with a value (`prohibited`).
pub(crate) fn prohibit(validator: &mut Validator<'_>, fields: &[&'static str]) {
    for field in fields {
        validator.field(field, &[Rule::Prohibited]);
    }
}

/// The web forms' `unique` message worded for a program, which a new goal of no valid kind
/// doesn't get (`SavingsGoalWriteRules::otherKindFieldRules`).
pub(crate) fn name_unique_message(reworded: bool, name: &Value) -> String {
    if reworded {
        format!(
            "A label or goal named \"{}\" already exists. Pick another name.",
            cast_to_string(name)
        )
    } else {
        "The :attribute has already been taken.".to_owned()
    }
}

/// `otherKindFieldRules`' messages: a field of the other kind names the kind it belongs to.
pub(crate) fn other_kind_messages(validator: &mut Validator<'_>, kind: SavingsGoalKind) {
    let (fields, other): (&[&str], &str) = match kind {
        SavingsGoalKind::Monthly => (&ONE_OFF_FIELDS, "one_off"),
        SavingsGoalKind::OneOff => (&MONTHLY_FIELDS, "monthly"),
    };
    for field in fields
        .iter()
        .chain((kind == SavingsGoalKind::OneOff).then_some(&AUTO_TAG))
    {
        validator.message(
            format!("{field}.prohibited"),
            format!(
                "{field} only applies to {other} goals; this one is {}.",
                enum_value(kind)
            ),
        );
    }
}

/// `amountLimitMessages`: the bounds with the figure in the user's money next to the minor units.
pub(crate) fn amount_limit_messages(validator: &mut Validator<'_>, user: &User) {
    let currency = &user.currency_code;
    for (field, min) in [
        ("target_amount", 1),
        ("monthly_target_amount", 1),
        ("initial_amount", 0),
    ] {
        validator
            .message(
                format!("{field}.min"),
                format!(
                    "{field} is in minor units of {currency}: at least :min, which is {}.",
                    money::format(min, currency)
                ),
            )
            .message(
                format!("{field}.max"),
                format!(
                    "{field} is in minor units of {currency}: at most :max, which is {}.",
                    money::format(SavingsGoal::MAX_AMOUNT, currency)
                ),
            );
    }
}

/// A date rule (`after:today`, `after_or_equal:…`) on a field that also has `date_format`: the
/// value read with the format, or else as `Carbon::parse` reads it; one that reads as no day
/// fails.
fn date_compare(
    bound: Date,
    written: &'static str,
    fits: impl Fn(Date, Date) -> bool,
) -> impl Fn(&Value) -> Option<String> {
    move |value| {
        let fine = formatted_day(value).is_some_and(|day| fits(day, bound));
        (!fine).then(|| format!("The :attribute field must be a date {written}."))
    }
}

/// The goal a valid create input describes (`createFromInput`'s reading of it).
pub(crate) fn new_goal(input: &ApiInput, kind: Option<SavingsGoalKind>, account: Option<Account>) -> NewGoal {
    let monthly = kind == Some(SavingsGoalKind::Monthly);

    NewGoal {
        name: input.text("name").unwrap_or_default().to_owned(),
        kind: if monthly {
            SavingsGoalKind::Monthly
        } else {
            SavingsGoalKind::OneOff
        },
        target_amount: input.get("target_amount").map_or(0, int_value),
        initial_amount: input
            .get("initial_amount")
            .filter(|value| !value.is_null())
            .map_or(0, int_value),
        target_date: input.text("target_date").and_then(strict_day),
        monthly_target: monthly.then(|| monthly_target(input)).flatten(),
        notify_on_month_end_reminder: input
            .get("notify_on_month_end_reminder")
            .filter(|value| !value.is_null())
            .map(boolean_input),
        auto_tag_account: account.filter(|_| monthly),
        count_current_balance: false,
    }
}

/// The edit a valid input asks of `goal` (`update`'s reading of it): only what was sent.
pub(crate) fn goal_changes(input: &ApiInput, goal: &SavingsGoal) -> GoalChanges {
    let mut changes = GoalChanges {
        name: input.text("name").map(str::to_owned),
        ..GoalChanges::default()
    };
    if goal.is_monthly() {
        changes.notify_on_month_end_reminder = input.get("notify_on_month_end_reminder").map(boolean_input);
        changes.monthly_target = monthly_target(input);
    } else {
        changes.target_amount = input.get("target_amount").map(int_value);
        changes.initial_amount = input.get("initial_amount").map(int_value);
        changes.target_date = input
            .get("target_date")
            .map(|value| value.as_str().and_then(strict_day));
    }

    changes
}

/// `monthlyTarget`: the type sent with the value it uses.
fn monthly_target(input: &ApiInput) -> Option<MonthlyTarget> {
    let kind = input
        .get("monthly_target_type")
        .and_then(|value| enum_from::<MonthlyTargetType>(&cast_to_string(value)))?;

    Some(MonthlyTarget {
        kind,
        amount: (kind == MonthlyTargetType::Amount)
            .then(|| input.get("monthly_target_amount").map(int_value))
            .flatten(),
        rate: (kind == MonthlyTargetType::IncomeRate)
            .then(|| input.get("monthly_target_rate").and_then(rate_value))
            .flatten(),
    })
}

/// `(float) $rate`, as the two-decimal column stores it.
fn rate_value(value: &Value) -> Option<Decimal> {
    let text = cast_to_string(value);
    let text = text.trim();

    text.parse()
        .ok()
        .or_else(|| text.parse::<f64>().ok()?.to_string().parse().ok())
}

async fn fresh(id: Uuid) -> laravel::Result<SavingsGoal> {
    SavingsGoal::find_or_fail(id).await
}

async fn answer(user: &User, goal: SavingsGoal) -> laravel::Result<Json<Value>> {
    let shown = shown(user, vec![goal]).await?;

    Ok(Json(json!({ "data": shown.into_iter().next() })))
}

/// The goals as `SavingsGoalResource` shows them, in order: the progress of the one-off ones and
/// the months of the monthly ones each read in one batch (`SavingsGoalPresenter::many`).
async fn shown(user: &User, mut goals: Vec<SavingsGoal>) -> laravel::Result<Vec<Value>> {
    goals.load(SavingsGoal::user).await?;
    let mut rows = figures(&goals).await?;

    Ok(goals
        .iter()
        .map(|goal| resource(user, goal, rows.remove(&goal.id).unwrap_or(Value::Null)))
        .collect())
}

/// What `SavingsGoalPresenter` works out for each goal, by its id: the target and the progress of a
/// one-off goal, the target and the months of a monthly one. Reads each goal's loaded `user`.
pub(crate) async fn figures(goals: &[SavingsGoal]) -> laravel::Result<HashMap<Uuid, Value>> {
    let (monthly, one_off): (Vec<SavingsGoal>, Vec<SavingsGoal>) =
        goals.iter().cloned().partition(SavingsGoal::is_monthly);

    let mut rows: HashMap<Uuid, Value> = HashMap::new();
    for row in SavingsGoal::with_stats(&one_off).await? {
        if let Some(id) = row["id"].as_str().and_then(crate::rules::laravel_uuid) {
            rows.insert(
                id,
                json!({
                    "target_amount": row["target_amount"],
                    "initial_amount": row["initial_amount"],
                    "target_date": row["stats"]["target_date"],
                    "progress": row["stats"],
                }),
            );
        }
    }
    let mut stats = monthly::for_goals(&monthly).await?;
    for goal in &monthly {
        let stats = stats.remove(&goal.id).or_abort(500)?;
        // Serialized as the model's `toArray()`, the rate as PHP writes a float.
        let attributes = serde_json::to_value(goal)?;
        rows.insert(
            goal.id,
            json!({
                "monthly_target_type": attributes["monthly_target_type"],
                "monthly_target_amount": attributes["monthly_target_amount"],
                "monthly_target_rate": attributes["monthly_target_rate"],
                "notify_on_month_end_reminder": attributes["notify_on_month_end_reminder"],
                "monthly": monthly_block(&serde_json::to_value(&stats)?),
            }),
        );
    }

    Ok(rows)
}

/// `SavingsGoalPresenter::monthlyBlock`.
fn monthly_block(stats: &Value) -> Value {
    let current = &stats["current"];

    json!({
        "current": current_month(current),
        "history": stats["history"].as_array().map(|history| history.iter().map(month).collect::<Vec<_>>()),
        "months_met": stats["months_met"],
        "months_closed": stats["months_closed"],
        "cumulative_difference": stats["cumulative_difference"],
        "streak": stats["streak"],
        "best_streak": stats["best_streak"],
    })
}

/// `SavingsGoalPresenter::currentMonth`: the month in progress with what is left, or null.
pub(super) fn current_month(current: &Value) -> Value {
    if current.is_null() {
        return Value::Null;
    }

    let mut shown = month(current);
    shown["remaining"] = current["remaining"].clone();
    shown["days_left"] = current["days_left"].clone();
    shown
}

/// `SavingsGoalPresenter::month`.
fn month(entry: &Value) -> Value {
    json!({
        "month": entry["month"],
        "target": entry["target"],
        "saved": entry["saved"],
        "difference": entry["difference"],
        "status": entry["status"],
        "income_base": entry["income_base"],
    })
}

/// `SavingsGoalResource`, from the goal and the presenter's figures for it.
// @parity api-resource:App\Http\Resources\V1\SavingsGoalResource
fn resource(user: &User, goal: &SavingsGoal, row: Value) -> Value {
    json!({
        "id": goal.id,
        "space_id": goal.space_id,
        "name": goal.name,
        "kind": enum_value(goal.kind),
        "label_id": goal.label_id,
        "currency": user.currency_code,
        "target_amount": row["target_amount"],
        "initial_amount": row["initial_amount"],
        "target_date": row["target_date"],
        "progress": row["progress"],
        "monthly_target_type": row["monthly_target_type"],
        "monthly_target_amount": row["monthly_target_amount"],
        "monthly_target_rate": row["monthly_target_rate"],
        "notify_on_month_end_reminder": row["notify_on_month_end_reminder"],
        "auto_tag_account_id": goal.auto_tag_account_id,
        "monthly": row["monthly"],
        "archived_at": goal.archived_at.map(model_date::iso8601),
        "created_at": goal.created_at.map(model_date::iso8601),
        "updated_at": goal.updated_at.map(model_date::iso8601),
    })
}
