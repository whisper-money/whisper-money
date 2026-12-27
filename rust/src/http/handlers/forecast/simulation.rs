//! `App\Http\Controllers\Forecast\ForecastSimulationController`: "See it first in the forecast" on
//! the page's sheets. The user describes a line as they would add it, or a change to one as they
//! would save it, and the page shows the forecast with it before they decide. Simulating stores
//! nothing ([`ForecastSimulation`]). Each answers with the page the user came from.

use laravel::prelude::*;
use laravel::session::Session;
use serde_json::Value;

use super::{items, scope};
use crate::http::redirects::back;
use crate::models::{ForecastItem, User};
use crate::services::forecast::simulation::{ForecastSimulation, is_change};

/// Simulates a line the user is thinking of.
// @parity route:POST /forecast/simulation
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    let fields = items::validated_line_fields(&user, space_id, &scope::body(&request)?).await?;
    ForecastSimulation::new(&session, &user, space_id).put(&fields);

    Ok(back(&request))
}

/// Simulates a change to one of the user's lines.
// @parity route:POST /forecast/simulation/items/{item}
pub async fn store_change(
    Authenticated(mut user): Authenticated<User>,
    item: ForecastItem,
    session: Session,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    scope::editable_item(&user, space_id, &item).await?;
    let fields = items::validated_change_fields(&user, &item, &scope::body(&request)?).await?;
    ForecastSimulation::new(&session, &user, space_id).put_change(&item, fields);

    Ok(back(&request))
}

/// Keeps what is simulated: adds the line to the plan, or saves the change. Its fields are checked
/// again as if the user saved them now: the session may outlive an account, a category or a month
/// the user could change. A line the user no longer forecasts has nothing to change.
// @parity route:POST /forecast/simulation/apply
pub async fn apply(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    let simulation = ForecastSimulation::new(&session, &user, space_id);
    let Some(fields) = simulation.fields() else {
        return Ok(back(&request));
    };

    if !is_change(&fields) {
        items::add_line(&user, space_id, &Value::Object(fields)).await?;
    } else if let Some(line) = simulation.changed_item().await? {
        items::change_line(&user, line.item, &Value::Object(fields)).await?;
    }
    simulation.forget();

    Ok(back(&request))
}

/// Keeps the line as the user changed it in the add sheet opened from the simulation, in place of
/// the one simulated.
// @parity route:POST /forecast/simulation/keep
pub async fn keep(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    items::add_line(&user, space_id, &scope::body(&request)?).await?;
    ForecastSimulation::new(&session, &user, space_id).forget();

    Ok(back(&request))
}

/// Saves the change as the user changed it in the line sheet opened from the simulation, in place
/// of the one simulated.
// @parity route:POST /forecast/simulation/items/{item}/keep
pub async fn keep_change(
    Authenticated(mut user): Authenticated<User>,
    item: ForecastItem,
    session: Session,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    scope::editable_item(&user, space_id, &item).await?;
    items::change_line(&user, item, &scope::body(&request)?).await?;
    ForecastSimulation::new(&session, &user, space_id).forget();

    Ok(back(&request))
}

/// Discards the simulation, which leaves the forecast as it was.
// @parity route:DELETE /forecast/simulation
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    ForecastSimulation::new(&session, &user, space_id).forget();

    Ok(back(&request))
}
