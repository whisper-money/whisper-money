//! `App\Http\Controllers\Forecast\ForecastReviewController`: the forecast's review, once the user
//! has seen how each category is estimated: they add the yearly suggestions they want, dismiss the
//! rest and type in their other yearly or one-off payments. Users without Pro answer it too; what
//! they see of the result is the forecast page's business.

use std::collections::HashMap;

use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::Value;
use url::form_urlencoded;

use super::scope::{self, MAX_REVIEW_AMOUNT};
use crate::enums::ForecastFrequency;
use crate::http::redirects::back;
use crate::models::User;
use crate::rules::{RawInput, attribute};
use crate::services::forecast::review_confirmation::{self, Answers, ManualPayment};

const MAX_ANNUAL: usize = 200;
const MAX_DISMISSED: usize = 400;
const MAX_MANUAL: usize = 50;

/// `StoreForecastReviewRequest`: the keys of the yearly suggestions added, those of the ones left
/// out, and the yearly or one-off payments typed in, with a signed amount in the account's minor
/// units. Accounts must be ones the forecast includes, so another user's ids are refused.
// @parity form-request:App\Http\Requests\Forecast\StoreForecastReviewRequest
async fn validated(user: &User, space_id: Uuid, body: &Value) -> laravel::Result<Answers> {
    let included = scope::included_accounts(user.id, space_id).await?;
    let mut input = RawInput::default();

    let annual = keys(&mut input, body, "annual", MAX_ANNUAL, true);
    let dismissed = keys(&mut input, body, "dismissed", MAX_DISMISSED, false);
    let manual = payments(&mut input, body, &included);

    Ok(input.validated(
        annual
            .zip(dismissed)
            .zip(manual)
            .map(|((annual, dismissed), manual)| Answers {
                annual,
                dismissed,
                manual,
            }),
    )?)
}

/// `present|array|max:N` and `*` of `required|string|max:1000` (`distinct` too for `distinct`).
fn keys(input: &mut RawInput, body: &Value, field: &str, max: usize, distinct: bool) -> Option<Vec<String>> {
    let items = list(input, body, field, max)?;
    let mut keys = Vec::with_capacity(items.len());
    let mut valid = true;
    for (index, item) in items.iter().enumerate() {
        let name = format!("{field}.{index}");
        let required = if distinct {
            input.required(&name, Some(item))
        } else {
            Some(item)
        };
        let Some(text) = required.and_then(|item| input.text(&name, item, 1000)) else {
            valid = false;
            continue;
        };
        if distinct && items.iter().filter(|other| other.as_str() == Some(text)).count() > 1 {
            input.reject(&name, &format!("The {} field has a duplicate value.", attribute(&name)));
            valid = false;
        }
        keys.push(text.to_owned());
    }

    valid.then_some(keys)
}

/// `present|array|max:N`.
fn list<'a>(input: &mut RawInput, body: &'a Value, field: &str, max: usize) -> Option<&'a Vec<Value>> {
    let Some(value) = body.get(field) else {
        input.reject(field, &format!("The {} field must be present.", attribute(field)));
        return None;
    };
    let Some(items) = value.as_array() else {
        input.reject(field, &format!("The {} field must be an array.", attribute(field)));
        return None;
    };
    input.max_items(field, items.len(), max);

    (items.len() <= max).then_some(items)
}

fn payments(input: &mut RawInput, body: &Value, included: &[String]) -> Option<Vec<ManualPayment>> {
    let items = list(input, body, "manual", MAX_MANUAL)?;
    let payments: Vec<Option<ManualPayment>> = items
        .iter()
        .enumerate()
        .map(|(index, item)| payment(input, item, index, included))
        .collect();

    payments.into_iter().collect()
}

fn payment(input: &mut RawInput, item: &Value, index: usize, included: &[String]) -> Option<ManualPayment> {
    let field = |name: &str| format!("manual.{index}.{name}");
    let name = input
        .required(&field("name"), item.get("name"))
        .and_then(|value| input.text(&field("name"), value, 255));
    let amount = input.required(&field("amount"), item.get("amount")).and_then(|value| {
        let amount = input.integer(&field("amount"), Some(value))?;
        if amount == 0 {
            input.reject(
                &field("amount"),
                &format!("The selected {} is invalid.", attribute(&field("amount"))),
            );
            return None;
        }
        if !(-MAX_REVIEW_AMOUNT..=MAX_REVIEW_AMOUNT).contains(&amount) {
            input.reject(
                &field("amount"),
                &format!(
                    "The {} field must be between -{MAX_REVIEW_AMOUNT} and {MAX_REVIEW_AMOUNT}.",
                    attribute(&field("amount"))
                ),
            );
            return None;
        }

        Some(amount)
    });
    let month = input.required(&field("month"), item.get("month")).and_then(|value| {
        let month = input.integer(&field("month"), Some(value))?;
        if !(1..=12).contains(&month) {
            input.reject(
                &field("month"),
                &format!("The {} field must be between 1 and 12.", attribute(&field("month"))),
            );
            return None;
        }

        i8::try_from(month).ok()
    });
    let account_id = input
        .required(&field("accountId"), item.get("accountId"))
        .and_then(|value| scope::account(input, &field("accountId"), value, included));
    let frequency = input
        .required(&field("frequency"), item.get("frequency"))
        .and_then(|value| scope::choice::<ForecastFrequency>(input, &field("frequency"), value, &["yearly", "once"]));

    Some(ManualPayment {
        name: name?.to_owned(),
        amount: amount?,
        month: month?,
        account_id: account_id?,
        frequency: frequency?,
    })
}

/// The keys of each list in a form body as they were sent (`annual[10]` before `annual[2]`): the
/// parsed body keeps them sorted, and a PHP array keeps the order it was written in.
fn sent_order(request: &Request) -> HashMap<String, Vec<String>> {
    let mut order: HashMap<String, Vec<String>> = HashMap::new();
    for (name, _) in form_urlencoded::parse(request.content().map_or(&[][..], |bytes| &bytes[..])) {
        let Some((field, rest)) = name.split_once('[') else {
            continue;
        };
        let Some((key, _)) = rest.split_once(']') else {
            continue;
        };
        let keys = order.entry(field.to_owned()).or_default();
        if !keys.iter().any(|known| known == key) {
            keys.push(key.to_owned());
        }
    }

    order
}

/// A form body writes a list as `annual[0]=x`, which parses as an object (a PHP array is both),
/// and can't carry an empty one: `['annual' => []]` arrives with no field at all.
fn as_php_lists(request: &Request, mut body: Value) -> Value {
    let sent_as_form = !request.header("content-type").is_some_and(|kind| kind.contains("json"));
    let order = if sent_as_form {
        sent_order(request)
    } else {
        HashMap::new()
    };
    if let Some(fields) = body.as_object_mut() {
        for field in ["annual", "dismissed", "manual"] {
            match fields.get_mut(field) {
                Some(Value::Object(items)) => {
                    let mut items = std::mem::take(items);
                    let mut list: Vec<Value> = order
                        .get(field)
                        .into_iter()
                        .flatten()
                        .filter_map(|key| items.remove(key))
                        .collect();
                    list.extend(items.into_iter().map(|(_, item)| item));
                    fields.insert(field.to_owned(), Value::Array(list));
                }
                None if sent_as_form => {
                    fields.insert(field.to_owned(), Value::Array(Vec::new()));
                }
                _ => {}
            }
        }
    }

    body
}

/// Stores the answers of the review.
// @parity route:POST /forecast/review
pub async fn store(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    let answers = validated(&user, space_id, &as_php_lists(&request, scope::body(&request)?)).await?;
    review_confirmation::confirm(&user, space_id, &answers).await?;

    Ok(back(&request))
}
