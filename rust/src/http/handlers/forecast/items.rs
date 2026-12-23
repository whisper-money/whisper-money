//! `App\Http\Controllers\Forecast\ForecastItemController` and `ForecastItemDriftController`: the
//! concrete lines of the forecast: add one, change one occurrence or every one from a month on,
//! stop forecasting it, or accept the update its last payments suggest. Each answers with the page
//! the user came from, which the client reloads, so the recomputed forecast replaces its
//! optimistic one.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::invalid;
use serde_json::Value;

use super::scope::{self, MAX_AMOUNT};
use crate::enums::ForecastFrequency;
use crate::http::handlers::{php_boolean, translate};
use crate::http::redirects::back;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, ForecastItem, User};
use crate::rules::RawInput;
use crate::services::forecast::calendar::{month_key, on_day};
use crate::services::forecast::item_writer::{self, NewForecastLine};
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

/// `StoreForecastItemRequest`: a concrete line the user adds: a one-off or yearly charge or income,
/// or a transfer to another of their accounts or out of the app. What repeats every month or so is
/// already in its category's estimate, so only a transfer takes those repetitions. The amount comes
/// positive; its sign follows from the type. It starts today or later, and without Pro within the
/// next month.
// @parity form-request:App\Http\Requests\Forecast\StoreForecastItemRequest
async fn validated_new_line(user: &User, space_id: Uuid, body: &Value) -> laravel::Result<NewForecastLine> {
    let included = scope::included_accounts(user.id, space_id).await?;
    let is_transfer = body.get("type").and_then(Value::as_str) == Some("transfer");
    let mut input = RawInput::default();

    let kind = input
        .required("type", body.get("type"))
        .and_then(|value| input.one_of("type", value, &["expense", "income", "transfer"]));
    let name = match scope::nullable(body, "name") {
        Some(name) => input.text("name", name, 255),
        None if !is_transfer => {
            input.reject("name", "The name field is required unless type is in transfer.");
            None
        }
        None => None,
    };
    let account_id = input
        .required("account_id", body.get("account_id"))
        .and_then(|value| scope::account(&mut input, "account_id", value, &included));
    let destination = scope::nullable(body, "destination_account_id").and_then(|value| {
        if !is_transfer {
            input.reject(
                "destination_account_id",
                "The destination account id field is prohibited unless type is in transfer.",
            );
            None
        } else if value.as_str().is_some() && value == &body["account_id"] {
            input.reject(
                "destination_account_id",
                "The destination account id field and account id must be different.",
            );
            None
        } else {
            scope::account(&mut input, "destination_account_id", value, &included)
        }
    });
    let external = body.get("destination_external").map(|value| {
        input.boolean("destination_external", value);
        php_boolean(value)
    });
    let category_id = scope::nullable(body, "category_id").and_then(|value| {
        let Some(id) = value.as_str() else {
            input.reject("category_id", "The category id field must be a string.");
            return None;
        };
        Some((id.to_owned(), is_transfer))
    });
    let category_id = match category_id {
        Some((_, true)) => {
            input.reject(
                "category_id",
                "The category id field is prohibited when type is transfer.",
            );
            None
        }
        Some((id, false)) => {
            if scope::owns_category(user.id, &id, false).await? {
                id.parse::<Uuid>().ok()
            } else {
                input.reject("category_id", "The selected category id is invalid.");
                None
            }
        }
        None => None,
    };
    let amount = input
        .required("amount", body.get("amount"))
        .and_then(|value| scope::integer_between(&mut input, "amount", value, 1, MAX_AMOUNT));
    let date = input.day("date", body.get("date"));
    let frequency = input.required("frequency", body.get("frequency")).and_then(|value| {
        let choices: &[&str] = if is_transfer {
            &ANY_FREQUENCY
        } else {
            &ONE_TIME_OR_YEARLY
        };
        scope::choice::<ForecastFrequency>(&mut input, "frequency", value, choices)
    });
    let ends_on = scope::nullable(body, "ends_on").and_then(|value| {
        let ends_on = input.day("ends_on", Some(value))?;
        if date.is_some_and(|date| ends_on < date) {
            input.reject("ends_on", "The ends on field must be a date after or equal to date.");
            return None;
        }

        Some(ends_on)
    });
    let line = (|| {
        let amount = amount?;
        Some(NewForecastLine {
            ends_on,
            category_id,
            destination_account_id: destination,
            destination_external: kind? == "transfer" && destination.is_none(),
            ..NewForecastLine::new(
                account_id?,
                name.map_or_else(String::new, |name| name.trim().to_owned()),
                if kind? == "income" { amount } else { -amount },
                frequency?,
                date?,
            )
        })
    })();
    let mut line = input.validated(line)?;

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
    // PHP's `trim($name) ?: __('Transfer')`: "0" is as empty as "".
    if line.name.is_empty() || line.name == "0" {
        line.name = translate("Transfer");
    }

    Ok(line)
}

/// Whether the two accounts hold the same currency.
async fn same_currency(account_id: Uuid, destination_id: Uuid) -> laravel::Result<bool> {
    let accounts = Account::query()
        .filter(Account::id.is_in(vec![account_id, destination_id]) & Account::not_deleted())
        .get()
        .await?;
    let mut currencies: Vec<&str> = accounts.iter().map(|account| account.currency_code.as_str()).collect();
    currencies.sort_unstable();
    currencies.dedup();

    Ok(currencies.len() == 1)
}

/// Adds a one-off or yearly line, or a transfer.
// @parity route:POST /forecast/items
pub async fn store(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let body = scope::body(&request)?;
    let space_id = user.active_space().await?.id;
    let line = validated_new_line(&user, space_id, &body).await?;
    item_writer::create(&user, space_id, line).await?;

    Ok(back(&request))
}

/// What `UpdateForecastItemRequest` reads of a change to one occurrence of a line ("only this
/// month") or to it and every one after it ("from this month on"). `occurrence_date` is the date
/// the schedule gives the occurrence. The amount comes positive and keeps the line's sign; a new
/// repetition only applies from here on.
struct ItemChange {
    from_here: bool,
    occurrence_date: Date,
    amount: Option<i64>,
    frequency: Option<ForecastFrequency>,
    day: Option<i8>,
}

// @parity form-request:App\Http\Requests\Forecast\UpdateForecastItemRequest
async fn validated_change(user: &User, item: &ForecastItem, body: &Value) -> laravel::Result<ItemChange> {
    let mut input = RawInput::default();
    let scope_of = input
        .required("scope", body.get("scope"))
        .and_then(|value| input.one_of("scope", value, &["occurrence", "from_here"]));
    let occurrence_date = input.day("occurrence_date", body.get("occurrence_date"));
    let amount = scope::nullable(body, "amount")
        .and_then(|value| scope::integer_between(&mut input, "amount", value, 1, MAX_AMOUNT));
    let frequency = scope::nullable(body, "frequency").and_then(|value| {
        if scope_of != Some("from_here") {
            input.reject(
                "frequency",
                "The frequency field is prohibited unless scope is in from_here.",
            );
            return None;
        }
        scope::choice::<ForecastFrequency>(&mut input, "frequency", value, &ANY_FREQUENCY)
    });
    let day = scope::nullable(body, "day").and_then(|value| {
        let day = input.integer("day", Some(value))?;
        if !(1..=31).contains(&day) {
            input.reject("day", "The day field must be between 1 and 31.");
            return None;
        }

        i8::try_from(day).ok()
    });
    let change = input.validated(
        scope_of
            .zip(occurrence_date)
            .map(|(scope_of, occurrence_date)| ItemChange {
                from_here: scope_of == "from_here",
                occurrence_date,
                amount,
                frequency,
                day,
            }),
    )?;

    let schedule = ExpandableItem::load(item.id).await?.without_overrides();
    let on_schedule = !occurrences::expand([&schedule], change.occurrence_date, change.occurrence_date).is_empty();
    if !on_schedule || !edit_window::allows_occurrence(user, item.id, change.occurrence_date).await? {
        invalid!(occurrence_date => translate("This month can no longer be changed."));
    }
    if let Some(day) = change.day
        && !edit_window::allows_new_date(user, on_day(change.occurrence_date, day)).await?
    {
        invalid!(day => translate("Choose a day from today within the months you can plan."));
    }

    Ok(change)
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
    let body = scope::body(&request)?;
    let change = validated_change(&user, &item, &body).await?;
    let amount = match change.amount {
        // The amount comes positive and keeps the sign of the line on that occurrence.
        Some(amount) => {
            let income = item_writer::amount_on(item.id, change.occurrence_date)
                .await?
                .unwrap_or(0)
                > 0;
            Some(if income { amount } else { -amount })
        }
        None => None,
    };

    if change.from_here {
        item_writer::change_from_here(
            &user,
            item,
            change.occurrence_date,
            amount,
            change.frequency,
            change.day,
        )
        .await?;
    } else {
        let moved_to = change.day.map(|day| on_day(change.occurrence_date, day));
        item_writer::change_occurrence(&item, change.occurrence_date, amount, moved_to).await?;
    }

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
    item_writer::change_from_here(&user, item, from, Some(suggestion.amount), None, None).await?;

    Ok(back(&request))
}
