//! `InstitutionController`: the banks of a country for the picker.

use laravel::prelude::*;
use serde_json::Value;

use super::unavailable;
use crate::config::services::Services;
use crate::rules::RawInput;
use crate::services::banking::BankingError;
use crate::services::banking::enable_banking::EnableBankingProvider;

// @parity form-request:App\Http\Requests\OpenBanking\ListInstitutionsRequest
#[laravel::query]
pub struct ListInstitutions {
    country: Option<Value>,
}

/// An install without open banking answers an empty catalogue rather than an error: the picker
/// merges it with the API-key providers it knows by itself, so they stay pickable.
// @parity route:GET /open-banking/institutions
pub async fn index(Query(query): Query<ListInstitutions>) -> laravel::Result<Response> {
    let mut input = RawInput::default();
    let country = input.sized_text("country", query.country.as_ref(), 2);
    let country = input.validated(country)?;

    if !Services::current().await?.open_banking_enabled {
        return Ok(Json(Vec::<Value>::new()).into_response());
    }

    match EnableBankingProvider::configured().await?.institutions(country).await {
        Ok(institutions) => Ok(Json(institutions).into_response()),
        Err(BankingError::Transient(_)) => Ok(unavailable("message")),
        Err(error) => Err(error.into()),
    }
}
