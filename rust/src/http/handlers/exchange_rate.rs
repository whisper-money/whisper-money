//! `App\Http\Controllers\Api\ExchangeRateController`: one amount converted between two currencies,
//! for the transaction modal.

use laravel::prelude::*;
use serde_json::{Value, json};

use crate::rules::RawInput;
use crate::services::exchange_rates::ExchangeRates;

/// `ExchangeRateRequest`'s fields, as the query string holds them, checked by [`RawInput`].
// @parity form-request:App\Http\Requests\Api\ExchangeRateRequest
#[laravel::query]
pub struct Conversion {
    from: Option<String>,
    to: Option<String>,
    amount: Option<String>,
    date: Option<String>,
}

/// The amount in the target currency, `null` when the day holds no rate: the modal then shows
/// the original alone rather than a figure it couldn't convert.
// @parity route:GET /api/exchange-rate
pub async fn show(Query(query): Query<Conversion>) -> laravel::Result<Json<Value>> {
    let value = |field: &Option<String>| field.clone().map(Value::String);
    let (from, to, amount, date) = (
        value(&query.from),
        value(&query.to),
        value(&query.amount),
        value(&query.date),
    );

    let mut input = RawInput::default();
    let from = input.currency_code("from", from.as_ref());
    let to = input.currency_code("to", to.as_ref());
    let amount = input.integer("amount", amount.as_ref());
    let date = input.day("date", date.as_ref());
    input.finish()?;
    let (Some(from), Some(to), Some(amount), Some(date)) = (from, to, amount, date) else {
        unreachable!("every field passed its rules");
    };

    let amount = ExchangeRates::default().convert_or_null(from, to, amount, date).await?;

    Ok(Json(json!({ "amount": amount })))
}
