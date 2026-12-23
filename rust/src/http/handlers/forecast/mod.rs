//! `App\Http\Controllers\ForecastController`: the cash-flow forecast page, behind the Forecast
//! flag.

pub mod account_settings;
pub mod alert_snoozes;
pub mod estimates;
pub mod items;
pub mod recurring_charges;
pub mod review_answers;
pub mod scope;
pub mod spikes;
pub mod start_over;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;

use crate::models::concerns::{BelongsToSpace, SoftDeletes};
use crate::models::{Account, AccountPolicy, ForecastItem, ForecastReviewCompletion, User};
use crate::rules::{laravel_uuid, php_int_cast};
use crate::services::forecast::presenter::{self, ALL_ACCOUNTS, MY_ACCOUNTS};
use crate::services::forecast::{review, suggestions};

const HORIZONS: [i32; 3] = [3, 6, 12];
const DEFAULT_HORIZON: i32 = 12;

/// `ShowForecastRequest`: the account asked for (an id, `all`, `mine` or nothing) and the months
/// shown. An account of someone else's is a 404.
// @parity form-request:App\Http\Requests\Forecast\ShowForecastRequest
#[laravel::query]
pub struct ShowForecast {
    account: Option<String>,
    horizon: Option<String>,
}

impl ShowForecast {
    /// The account asked for, after `TrimStrings` and `ConvertEmptyStringsToNull`.
    fn account(&self) -> Option<&str> {
        self.account
            .as_deref()
            .map(str::trim)
            .filter(|account| !account.is_empty())
    }

    /// The id of the one account asked for, if any.
    fn account_id(&self) -> Option<&str> {
        self.account()
            .filter(|account| ![ALL_ACCOUNTS, MY_ACCOUNTS].contains(account))
    }

    fn horizon(&self) -> i32 {
        let horizon = self.horizon.as_deref().map_or(0, php_int_cast);
        let horizon = i32::try_from(horizon).unwrap_or(0);
        if HORIZONS.contains(&horizon) {
            horizon
        } else {
            DEFAULT_HORIZON
        }
    }
}

/// The forecast of the account asked for, the review's prompt, and, deferred, how many yearly
/// lines the history suggests; the review itself only when the page asks for it.
// @parity route:GET /forecast
// @parity inertia:forecast/index
pub async fn index(
    Authenticated(mut user): Authenticated<User>,
    Query(query): Query<ShowForecast>,
) -> laravel::Result<Page> {
    if let Some(account) = viewed_account(&query).await?
        && !user.can(AccountPolicy::view, &account).await?
    {
        return Err(laravel::abort(404));
    }

    let space_id = user.active_space().await?.id;
    let page = presenter::present(&user, space_id, query.account(), query.horizon()).await?;
    let has_lines = ForecastItem::any_live(user.id, space_id).await?;
    let reviewed = ForecastReviewCompletion::query()
        .filter(ForecastReviewCompletion::user_id.eq(user.id) & ForecastReviewCompletion::for_space(space_id))
        .exists()
        .await?;

    Ok(inertia::render(
        "forecast/index",
        props! {
            forecast => page.forecast,
            projectionInput => page.projection_input,
            // Simulating isn't ported yet; the page reads a missing prop as a simulation and crashes.
            simulation => serde_json::Value::Null,
            reviewPrompt => serde_json::json!({ "hasLines": has_lines, "reviewed": reviewed }),
            newSuggestionCount => inertia::defer({
                let user = user.clone();
                async move || suggestions::count(&user, space_id).await
            }),
            review => inertia::optional(async move || review::present(&user, space_id, None).await),
        },
    ))
}

/// The live account the query names, whoever's it is. Only a hyphenated id can name one, as the
/// `char(36)` column PHP compares it with.
async fn viewed_account(query: &ShowForecast) -> laravel::Result<Option<Account>> {
    let Some(id) = query.account_id().and_then(laravel_uuid) else {
        return Ok(None);
    };

    Account::query()
        .filter(Account::id.eq(id) & Account::not_deleted())
        .first()
        .await
}
