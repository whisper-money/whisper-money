//! `App\Http\Controllers\Api\ConvertedAmountsController`: many amounts converted into the user's
//! currency, each at its own date, for the day totals of the transactions table. The table asks
//! for all its foreign rows at once, so a page of them never turns into a request per row.

use laravel::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

use crate::models::User;
use crate::rules::RawInput;
use crate::services::exchange_rates::ExchangeRates;

/// The most amounts one request converts: a few loaded pages of the transactions table.
const MAX_ITEMS: usize = 500;

struct Item<'a> {
    from: &'a str,
    amount: i64,
    date: Date,
}

/// The amounts in the user's currency, in the order asked, `null` where the day holds no rate:
/// the table leaves that day's total out rather than print a wrong figure.
// @parity route:POST /api/converted-amounts
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let body: Value = request.parse()?;
    let items = validated(&body)?;

    let mut rates = ExchangeRates::default();
    let dates: Vec<Date> = items.iter().map(|item| item.date).collect();
    rates.preload(&user.currency_code, &dates).await?;

    let mut amounts = Vec::with_capacity(items.len());
    for item in items {
        amounts.push(
            rates
                .convert_or_null(item.from, &user.currency_code, item.amount, item.date)
                .await?,
        );
    }

    Ok(Json(json!({ "amounts": amounts })))
}

/// `ConvertedAmountsRequest`: `items` required, a list of at most 500, each with a three-letter
/// `from`, an integer `amount` and a `Y-m-d` `date`. Like Laravel, the errors come rule by rule:
/// every item's `from`, then every `amount`, then every `date`.
// @parity form-request:App\Http\Requests\Api\ConvertedAmountsRequest
fn validated(body: &Value) -> laravel::Result<Vec<Item<'_>>> {
    let mut input = RawInput::default();
    let items: Vec<(String, &Value)> = match input.required("items", body.get("items")) {
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        Some(Value::Object(items)) => items.iter().map(|(key, item)| (key.clone(), item)).collect(),
        Some(_) => {
            input.reject("items", "The items field must be an array.");
            Vec::new()
        }
        None => Vec::new(),
    };
    input.max_items("items", items.len(), MAX_ITEMS);

    let field = |key: &str, name: &str| format!("items.{key}.{name}");
    let froms: Vec<_> = items
        .iter()
        .map(|(key, item)| input.currency_code(&field(key, "from"), item.get("from")))
        .collect();
    let amounts: Vec<_> = items
        .iter()
        .map(|(key, item)| input.integer(&field(key, "amount"), item.get("amount")))
        .collect();
    let dates: Vec<_> = items
        .iter()
        .map(|(key, item)| input.day(&field(key, "date"), item.get("date")))
        .collect();
    let checked = froms
        .into_iter()
        .zip(amounts)
        .zip(dates)
        .map(|((from, amount), date)| {
            Some(Item {
                from: from?,
                amount: amount?,
                date: date?,
            })
        })
        .collect::<Option<Vec<_>>>();

    Ok(input.validated(checked)?)
}
