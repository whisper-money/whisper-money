//! The dashboard page, its AI Connector notice's status and dismissal, "Hide" on its setup card,
//! and, under `/api/dashboard`, the net worth, the balance evolutions and the spending figures.

pub mod ai_connector_dismissal;
pub mod ai_connector_status;
pub mod balance_evolution;
mod form;
pub mod management;
pub mod net_worth;
pub mod placements;
pub mod setup_dismissal;
pub mod show;
pub mod spending;

pub use show::show;

use laravel::str::Uuid;

use super::api_v1::input::{ApiInput, Rule, Validator, carbon_moment, date, uuid_value};
use crate::services::period::Period;

/// The period asked for, validated with the action's own `rules`: any text that reads as a day will
/// do, and its time of day and timezone count.
///
/// # Errors
///
/// Fails, as a `422`, when a rule does, or for a year no date holds.
pub(crate) fn validated_period(input: &ApiInput, rules: impl FnOnce(&mut Validator<'_>)) -> laravel::Result<Period> {
    let mut validator = Validator::new(input);
    for bound in ["from", "to"] {
        validator.field(bound, &[Rule::Required, Rule::Check(&date)]);
    }
    rules(&mut validator);
    validator.finish()?;

    let bound = |field: &str| input.get(field).and_then(carbon_moment);

    bound("from")
        .zip(bound("to"))
        .and_then(|(from, to)| Period::between(&from, &to))
        .ok_or_else(|| laravel::abort(422))
}

/// The category an action drills into, once validated. The id is compared as text, so one not
/// written as ids are stored (lower case) matches no category: the nil id, which no category has,
/// stands in for it.
pub(crate) fn drill_parent(input: &ApiInput) -> Option<Uuid> {
    let id = input.get("parent").and_then(uuid_value)?;

    Some(if input.text("parent") == Some(id.to_string().as_str()) {
        id
    } else {
        Uuid::nil()
    })
}
