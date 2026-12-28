//! `App\Http\Controllers\Forecast\ForecastItemController` and `ForecastItemDriftController`: the
//! concrete lines of the forecast: add one, change one occurrence or every one from a month on,
//! stop forecasting it, or accept the update its last payments suggest. Each answers with the page
//! the user came from, which the client reloads, so the recomputed forecast replaces its
//! optimistic one.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde_json::{Map, Value};

use super::scope::{self, MAX_AMOUNT};
use crate::http::handlers::{boolean_input, translate};
use crate::http::redirects::back;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, ForecastItem, User};
use crate::rules::RawInput;
use crate::services::forecast::calendar::{month_key, on_day};
use crate::services::forecast::item_writer::{self, ItemEdit, NewForecastLine};
use crate::services::forecast::occurrences::{self, ExpandableItem};
use crate::services::forecast::{drift, edit_window};

const ANY_FREQUENCY: [&str; 7] = [
    "weekly",
    "monthly",
    "bimonthly",
    "quarterly",
    "semiannual",
    "yearly",
    "once",
];
const ONE_TIME_OR_YEARLY: [&str; 2] = ["once", "yearly"];

/// The fields that describe a line, and a change to one: what a simulation holds.
const LINE_FIELDS: [&str; 9] = [
    "type",
    "name",
    "account_id",
    "destination_account_id",
    "category_id",
    "amount",
    "date",
    "frequency",
    "ends_on",
];
const CHANGE_FIELDS: [&str; 5] = ["scope", "occurrence_date", "amount", "frequency", "day"];

/// The fields of the body named, those it has (`$this->safe()->only()`).
fn only(body: &Value, names: &[&str]) -> Map<String, Value> {
    names
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), body.get(*name)?.clone())))
        .collect()
}

/// `StoreForecastItemRequest`: a concrete line the user adds: a one-off or yearly charge or income,
/// or a transfer to another of their accounts or out of the app. What repeats every month or so is
/// already in its category's estimate, so only a transfer takes those repetitions. The amount comes
/// positive; its sign follows from the type. It starts today or later, and without Pro within the
/// next month.
// @parity form-request:App\Http\Requests\Forecast\StoreForecastItemRequest
///
/// Answers the fields that describe the line, as validated (`lineFields()`).
pub async fn validated_line_fields(user: &User, space_id: Uuid, body: &Value) -> laravel::Result<Map<String, Value>> {
    let included = scope::included_accounts(user.id, space_id).await?;
    let is_transfer = body.get("type").and_then(Value::as_str) == Some("transfer");
    let mut input = RawInput::default();

    if let Some(kind) = input.required("type", body.get("type")) {
        input.one_of("type", kind, &["expense", "income", "transfer"]);
    }
    if let Some(name) = scope::nullable(body, "name") {
        input.text("name", name, 255);
    } else if !is_transfer {
        input.reject("name", "The name field is required unless type is in transfer.");
    }
    if let Some(account) = input.required("account_id", body.get("account_id")) {
        scope::account(&mut input, "account_id", account, &included);
    }
    if let Some(destination) = scope::nullable(body, "destination_account_id") {
        if !is_transfer {
            input.reject(
                "destination_account_id",
                "The destination account id field is prohibited unless type is in transfer.",
            );
        } else if destination.is_string() && destination == &body["account_id"] {
            input.reject(
                "destination_account_id",
                "The destination account id field and account id must be different.",
            );
        } else {
            scope::account(&mut input, "destination_account_id", destination, &included);
        }
    }
    let external = body.get("destination_external").map(|value| {
        input.boolean("destination_external", value);
        boolean_input(value)
    });
    if let Some(category) = scope::nullable(body, "category_id") {
        match category.as_str() {
            None => input.reject("category_id", "The category id field must be a string."),
            Some(_) if is_transfer => input.reject(
                "category_id",
                "The category id field is prohibited when type is transfer.",
            ),
            Some(id) if !scope::owns_category(user.id, id, false).await? => {
                input.reject("category_id", "The selected category id is invalid.");
            }
            Some(_) => {}
        }
    }
    if let Some(amount) = input.required("amount", body.get("amount")) {
        scope::integer_between(&mut input, "amount", amount, 1, MAX_AMOUNT);
    }
    let date = input.day("date", body.get("date"));
    if let Some(frequency) = input.required("frequency", body.get("frequency")) {
        let choices: &[&str] = if is_transfer {
            &ANY_FREQUENCY
        } else {
            &ONE_TIME_OR_YEARLY
        };
        input.one_of("frequency", frequency, choices);
    }
    if let Some(ends_on) = scope::nullable(body, "ends_on")
        && let Some(ends_on) = input.day("ends_on", Some(ends_on))
        && date.is_some_and(|date| ends_on < date)
    {
        input.reject("ends_on", "The ends on field must be a date after or equal to date.");
    }
    input.validated(Some(()))?;
    let fields = only(body, &LINE_FIELDS);
    let line = NewForecastLine::from_input(&fields)?;

    // `after()`: all three checks run, whatever the first finds.
    let mut late = RawInput::default();
    if is_transfer && line.destination_account_id.is_none() && !external.unwrap_or(false) {
        late.reject("destination_account_id", &translate("Choose where the transfer goes."));
    }
    if let Some(destination) = line.destination_account_id
        && !same_currency(line.account_id, destination).await?
    {
        late.reject(
            "destination_account_id",
            &translate("A transfer goes between two accounts in the same currency."),
        );
    }
    if !edit_window::allows_new_date(user, line.anchor_date).await? {
        late.reject(
            "date",
            &translate("Choose a date from today within the months you can plan."),
        );
    }
    late.validated(Some(()))?;

    Ok(fields)
}

/// Whether the two accounts hold the same currency, whichever case each is stored in: PHP counts
/// them in SQL, where the collation ignores it.
async fn same_currency(account_id: Uuid, destination_id: Uuid) -> laravel::Result<bool> {
    let accounts = Account::query()
        .filter(Account::id.is_in(vec![account_id, destination_id]) & Account::not_deleted())
        .get()
        .await?;
    let mut currencies: Vec<String> = accounts
        .iter()
        .map(|account| account.currency_code.to_ascii_uppercase())
        .collect();
    currencies.sort_unstable();
    currencies.dedup();

    Ok(currencies.len() == 1)
}

/// Checks and adds the line the body describes.
pub async fn add_line(user: &User, space_id: Uuid, body: &Value) -> laravel::Result<()> {
    let fields = validated_line_fields(user, space_id, body).await?;
    item_writer::create(user, space_id, NewForecastLine::from_input(&fields)?).await?;

    Ok(())
}

/// Adds a one-off or yearly line, or a transfer.
// @parity route:POST /forecast/items
pub async fn store(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let body = scope::body(&request)?;
    let space_id = user.active_space().await?.id;
    add_line(&user, space_id, &body).await?;

    Ok(back(&request))
}

/// `UpdateForecastItemRequest`: a change to one occurrence of a line ("only this month") or to it
/// and every one after it ("from this month on"). `occurrence_date` is the date the schedule gives
/// the occurrence. The amount comes positive and keeps the line's sign; a new repetition only
/// applies from here on. Answers the fields that describe the change (`editFields()`).
// @parity form-request:App\Http\Requests\Forecast\UpdateForecastItemRequest
pub async fn validated_change_fields(
    user: &User,
    item: &ForecastItem,
    body: &Value,
) -> laravel::Result<Map<String, Value>> {
    let mut input = RawInput::default();
    let scope_of = input
        .required("scope", body.get("scope"))
        .and_then(|value| input.one_of("scope", value, &["occurrence", "from_here"]));
    let occurrence_date = input.day("occurrence_date", body.get("occurrence_date"));
    if let Some(amount) = scope::nullable(body, "amount") {
        scope::integer_between(&mut input, "amount", amount, 1, MAX_AMOUNT);
    }
    if let Some(frequency) = scope::nullable(body, "frequency") {
        if scope_of == Some("from_here") {
            input.one_of("frequency", frequency, &ANY_FREQUENCY);
        } else {
            input.reject(
                "frequency",
                "The frequency field is prohibited unless scope is in from_here.",
            );
        }
    }
    let day = scope::nullable(body, "day").and_then(|value| {
        let day = input.integer("day", Some(value))?;
        if !(1..=31).contains(&day) {
            input.reject("day", "The day field must be between 1 and 31.");
            return None;
        }

        i8::try_from(day).ok()
    });
    let occurrence_date = input.validated(occurrence_date)?;

    let schedule = ExpandableItem::load(item.id).await?.without_overrides();
    let on_schedule = !occurrences::expand([&schedule], occurrence_date, occurrence_date).is_empty();
    if !on_schedule || !edit_window::allows_occurrence(user, item.id, occurrence_date).await? {
        invalid!(occurrence_date => translate("This month can no longer be changed."));
    }
    if let Some(day) = day
        && !edit_window::allows_new_date(user, on_day(occurrence_date, day)).await?
    {
        invalid!(day => translate("Choose a day from today within the months you can plan."));
    }

    Ok(only(body, &CHANGE_FIELDS))
}

/// Checks and stores the change to the line the body describes.
pub async fn change_line(user: &User, item: ForecastItem, body: &Value) -> laravel::Result<()> {
    let fields = validated_change_fields(user, &item, body).await?;
    let edit = ItemEdit::from_input(&ExpandableItem::load(item.id).await?, &fields)?;
    item_writer::change(user, item, &edit).await?;

    Ok(())
}

/// Changes one occurrence of a line, or it and every one after it.
// @parity route:PATCH /forecast/items/{item}
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    item: ForecastItem,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    scope::editable_item(&user, space_id, &item).await?;
    change_line(&user, item, &scope::body(&request)?).await?;

    Ok(back(&request))
}

/// Stops forecasting a line.
// @parity route:DELETE /forecast/items/{item}
// @parity form-request:App\Http\Requests\Forecast\ForecastItemActionRequest
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    mut item: ForecastItem,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    scope::editable_item(&user, space_id, &item).await?;
    item_writer::archive(&mut item).await?;

    Ok(back(&request))
}

/// "Your rent is now 950. Update it?": accepts the update a line's last payments suggest.
// @parity route:POST /forecast/items/{item}/drift
pub async fn accept_drift(
    Authenticated(mut user): Authenticated<User>,
    item: ForecastItem,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    scope::editable_item(&user, space_id, &item).await?;
    let nothing = || translate("There is nothing to update on this line.");
    let Some(suggestion) = drift::suggestion_for(&item).await? else {
        invalid!(drift => nothing());
    };
    let from = drift::starts_on(&user, &item, &suggestion).await?;
    if !edit_window::allows_month(&user, &month_key(from)).await? {
        invalid!(drift => nothing());
    }
    let edit = ItemEdit {
        from_here: true,
        occurrence_date: from,
        amount: Some(suggestion.amount),
        frequency: None,
        day: None,
    };
    item_writer::change(&user, item, &edit).await?;

    Ok(back(&request))
}
