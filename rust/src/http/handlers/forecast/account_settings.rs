//! `App\Http\Controllers\Forecast\ForecastAccountSettingController`: the wanted minimum, the
//! yearly rate and whether the forecast covers an account. An account left out of the forecast has
//! no page of its own any more, so leaving out the one being looked at lands on the forecast's
//! default account; any other change stays where the user was.

use laravel::model::{FoundOrCreated, create, update};
use laravel::prelude::*;
use serde_json::Value;
use url::Url;

use super::scope::{self, MAX_AMOUNT};
use crate::http::handlers::boolean_input;
use crate::http::redirects::{back, previous_url};
use crate::models::{Account, ForecastAccountSetting, User};
use crate::rules::RawInput;
use crate::services::forecast::recurring;
use crate::support::money::round_half_away;

/// What `UpdateForecastAccountSettingRequest` reads: how one account takes part in the forecast.
/// The balance its owner wants to keep (minor units; `None` for none), the yearly growth of an
/// investment or property as a percentage (in basis points here), and whether the forecast covers
/// it at all. Each is `Some` only when the request sent it.
#[derive(Default)]
struct Settings {
    minimum_balance: Option<Option<i64>>,
    annual_rate_bps: Option<Option<i32>>,
    included: Option<bool>,
}

// @parity form-request:App\Http\Requests\Forecast\UpdateForecastAccountSettingRequest
fn validated(body: &Value) -> laravel::Result<Settings> {
    let mut input = RawInput::default();
    let mut settings = Settings::default();

    if let Some(value) = body.get("minimum_balance") {
        settings.minimum_balance = Some(match value {
            Value::Null => None,
            value => input.integer("minimum_balance", Some(value)).and_then(|balance| {
                if (-MAX_AMOUNT..=MAX_AMOUNT).contains(&balance) {
                    Some(balance)
                } else {
                    input.reject(
                        "minimum_balance",
                        &format!("The minimum balance field must be between -{MAX_AMOUNT} and {MAX_AMOUNT}."),
                    );
                    None
                }
            }),
        });
    }
    if let Some(value) = body.get("annual_rate") {
        settings.annual_rate_bps = Some(match value {
            Value::Null => None,
            value => input.numeric("annual_rate", Some(value)).and_then(|rate| {
                if (-100.0..=100.0).contains(&rate) {
                    #[allow(clippy::cast_possible_truncation, reason = "PHP's (int) cast, on a rate within 100")]
                    Some(round_half_away(rate * 100.0) as i32)
                } else {
                    input.reject("annual_rate", "The annual rate field must be between -100 and 100.");
                    None
                }
            }),
        });
    }
    if let Some(value) = body.get("included")
        && input.boolean("included", value).is_some()
    {
        settings.included = Some(boolean_input(value));
    }

    Ok(input.validated(Some(settings))?)
}

/// Whether the user changed the account from its own forecast page.
fn came_from(request: &Request, account: &Account) -> bool {
    let previous = previous_url(request);

    Url::parse(&previous).ok().is_some_and(|url| {
        url.query_pairs()
            .find(|(key, _)| key == "account")
            .is_some_and(|(_, value)| value == account.id.to_string())
    })
}

/// Saves how the account takes part in the forecast.
// @parity route:PATCH /forecast/accounts/{account}
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    account: Account,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    scope::editable_account(&user, space_id, &account).await?;
    let settings = validated(&scope::body(&request)?)?;

    let stored = ForecastAccountSetting::first_or_create(
        ForecastAccountSetting::account_id.eq(account.id),
        create!(ForecastAccountSetting {
            included: settings.included.unwrap_or(true),
            minimum_balance: settings.minimum_balance.flatten(),
            annual_rate_bps: settings.annual_rate_bps.flatten(),
            ..
        }),
    )
    .found_or_created()
    .await?;
    if let FoundOrCreated::Found(mut row) = stored {
        let minimum_balance = settings.minimum_balance.unwrap_or(row.minimum_balance);
        let annual_rate_bps = settings.annual_rate_bps.unwrap_or(row.annual_rate_bps);
        let included = settings.included.unwrap_or(row.included);
        update!(row {
            minimum_balance: minimum_balance,
            annual_rate_bps: annual_rate_bps,
            included: included
        })
        .await?;
    }

    if settings.included.is_some() {
        recurring::forget(user.id, space_id).await?;
    }

    if settings.included == Some(false) && came_from(&request, &account) {
        return Ok(Redirect::to(laravel::url::to("/forecast")));
    }

    Ok(back(&request))
}
