//! `App\Services\Forecast\ForecastSimulation`: what the user is simulating on the forecast page: a
//! new line they are thinking of, or a change to one they have. It is never stored with the
//! forecast: it lives in the session, one per space, and simulating one thing replaces the other.
//!
//! It holds the fields of the sheet as they were validated: the "add" sheet's for a new line, or
//! the line sheet's and the line's `item_id` for a change, so the sheet can open on them again.

use laravel::session::Session;
use laravel::str::Uuid;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::models::concerns::{Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{ForecastItem, User};
use crate::services::forecast::item_writer::{self, ItemEdit, NewForecastLine};
use crate::services::forecast::occurrences::ExpandableItem;
use crate::services::forecast::plan::{self, PlanItem};

const ITEM_ID: &str = "item_id";

/// The user's simulation in one space.
pub struct ForecastSimulation<'a> {
    session: &'a Session,
    user: &'a User,
    space_id: Uuid,
}

/// What the page is worked out with: the lines as the simulation leaves them (the new line, or the
/// line changed and the one it may carry on as), and what the page says about it.
pub struct Simulated {
    pub items: Vec<PlanItem>,
    /// The fields of a new line.
    pub fields: Option<Map<String, Value>>,
    pub change: Option<SimulatedChange>,
}

/// The change as the bar tells it and the line sheet opens on it again: the line as it is stored,
/// the amount its occurrence has without the change, and the fields of the change.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulatedChange {
    item_id: Uuid,
    name: String,
    account_id: Uuid,
    before: i64,
    definition: ExpandableItem,
    fields: Map<String, Value>,
}

impl<'a> ForecastSimulation<'a> {
    #[must_use]
    pub const fn new(session: &'a Session, user: &'a User, space_id: Uuid) -> Self {
        Self {
            session,
            user,
            space_id,
        }
    }

    /// Simulates the new line `fields` describe.
    pub fn put(&self, fields: &Map<String, Value>) {
        self.session.put(&self.key(), fields);
    }

    /// Simulates the change to the line `fields` describe.
    pub fn put_change(&self, item: &ForecastItem, mut fields: Map<String, Value>) {
        fields.insert(ITEM_ID.to_owned(), Value::String(item.id.to_string()));
        self.put(&fields);
    }

    /// The fields of what is being simulated, if anything.
    #[must_use]
    pub fn fields(&self) -> Option<Map<String, Value>> {
        self.session.get(&self.key())
    }

    /// What the page is worked out with. `None` when nothing is simulated, or when the line changed
    /// is no longer one the user forecasts, which ends the simulation.
    ///
    /// # Errors
    ///
    /// Fails when the line changed can't be read.
    pub async fn current(&self) -> laravel::Result<Option<Simulated>> {
        let Some(mut fields) = self.fields() else {
            return Ok(None);
        };
        if !is_change(&fields) {
            let line = item_writer::draft(self.user, self.space_id, NewForecastLine::from_input(&fields)?);

            return Ok(Some(Simulated {
                items: vec![line],
                fields: Some(fields),
                change: None,
            }));
        }

        let Some(line) = self.changed_item().await? else {
            return Ok(None);
        };
        fields.remove(ITEM_ID);
        let edit = ItemEdit::from_input(&line.expandable, &fields)?;
        let change = describe_change(&line, &edit, fields);

        Ok(Some(Simulated {
            items: item_writer::preview(self.user, line, &edit).await?,
            fields: None,
            change: Some(change),
        }))
    }

    /// The line the simulation changes, while the user still forecasts it: in the space, not
    /// archived, on an account the forecast includes. `None` otherwise, and the simulation ends.
    ///
    /// # Errors
    ///
    /// Fails when the line can't be read.
    pub async fn changed_item(&self) -> laravel::Result<Option<PlanItem>> {
        let id = self
            .fields()
            .and_then(|fields| fields.get(ITEM_ID)?.as_str()?.parse::<Uuid>().ok());
        let item = match id {
            Some(id) => self.forecast_item(id).await?,
            None => None,
        };
        if item.is_none() {
            self.forget();
        }

        Ok(item.map(PlanItem::stored))
    }

    async fn forecast_item(&self, id: Uuid) -> laravel::Result<Option<ForecastItem>> {
        let settings = plan::settings(self.user.id, self.space_id).await?;
        let included = plan::included(self.user.id, self.space_id, &settings).await?;

        ForecastItem::query()
            .filter(
                ForecastItem::id.eq(id)
                    & ForecastItem::user_id.eq(self.user.id)
                    & ForecastItem::for_space(self.space_id)
                    & ForecastItem::not_deleted()
                    & ForecastItem::not_archived()
                    & ForecastItem::account_id.is_in(included.iter().map(|account| account.id).collect::<Vec<_>>()),
            )
            .with((ForecastItem::versions_by_date(), ForecastItem::overrides))
            .first()
            .await
    }

    pub fn forget(&self) {
        self.session.forget(&self.key());
    }

    fn key(&self) -> String {
        format!("forecast.simulation.{}.{}", self.user.id, self.space_id)
    }
}

/// Whether the simulation changes a line instead of adding one.
#[must_use]
pub fn is_change(fields: &Map<String, Value>) -> bool {
    fields.get(ITEM_ID).is_some_and(|id| !id.is_null())
}

fn describe_change(line: &PlanItem, edit: &ItemEdit, fields: Map<String, Value>) -> SimulatedChange {
    let changed = line
        .expandable
        .overrides
        .iter()
        .find(|override_| override_.occurrence_date == edit.occurrence_date)
        .and_then(|override_| override_.amount);
    let before = changed.or_else(|| item_writer::amount_on(&line.expandable.versions, edit.occurrence_date));

    SimulatedChange {
        item_id: line.item.id,
        name: line.item.name.clone(),
        account_id: line.item.account_id,
        before: before.unwrap_or(0).abs(),
        definition: line.expandable.clone(),
        fields,
    }
}
