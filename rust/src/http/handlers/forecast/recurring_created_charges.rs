//! The recurring charges the user creates from the transactions they pick.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::validation::{InvalidInput, ValidRequest};

use super::recurring_charges::is_charge_key;
use crate::enums::{ForecastFrequency, RecurringChargeKind};
use crate::http::handlers::translate;
use crate::http::redirects::back;
use crate::models::concerns::SoftDeletes;
use crate::models::{ForecastRecurringCharge, Transaction, User};
use crate::rules::NotBefore1900;
use crate::services::forecast::recurring_created::{self, ChargeFields, Proposal, Refusal};

#[laravel::input]
#[validate(authenticated)]
pub struct PreviewRecurringCharge {
    #[validate(required, max_items(500), each(required, uuid))]
    transaction_ids: Vec<Uuid>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct StoreRecurringCharge {
    #[validate(required, max_items(500), each(required, uuid))]
    transaction_ids: Vec<Uuid>,
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, not_one_of([ForecastFrequency::Once]))]
    frequency: ForecastFrequency,
    /// Positive, in minor units of the account's currency; at most `scope::MAX_AMOUNT`.
    #[validate(required, min_value(1), max_value(100_000_000_000_000))]
    amount: i64,
    #[validate(required, NotBefore1900)]
    next_charge_on: Date,
    /// The last payment the page showed.
    #[validate(required)]
    last_charged_on: Date,
    #[validate(present, not_one_of([RecurringChargeKind::NotRecurring]))]
    kind: Option<RecurringChargeKind>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateRecurringCharge {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, not_one_of([ForecastFrequency::Once]))]
    frequency: ForecastFrequency,
    #[validate(required, min_value(1), max_value(100_000_000_000_000))]
    amount: i64,
    #[validate(required, NotBefore1900)]
    next_charge_on: Date,
    /// The last payment the page showed.
    #[validate(required)]
    last_charged_on: Date,
    #[validate(present, not_one_of([RecurringChargeKind::NotRecurring]))]
    kind: Option<RecurringChargeKind>,
}

/// The transactions with the ids, a 404 unless they are all the user's in the space.
async fn picked(user: &User, space_id: Uuid, mut ids: Vec<Uuid>) -> laravel::Result<Vec<Transaction>> {
    ids.sort_unstable();
    ids.dedup();
    let count = ids.len();
    let transactions = Transaction::query()
        .filter(
            Transaction::id.is_in(ids)
                & Transaction::user_id.eq(user.id)
                & Transaction::space_id.eq(Some(space_id))
                & Transaction::not_deleted(),
        )
        .with(Transaction::account)
        .with(Transaction::category)
        .get()
        .await?;
    if transactions.len() != count {
        return Err(laravel::abort(404));
    }

    Ok(transactions)
}

/// The refusal as the error of `transaction_ids`. With the charge one is in already, its key goes
/// under `charge_key`, for the page to open it.
fn refused(refusal: Refusal) -> laravel::Error {
    let mut charge_key = None;
    let message = match refusal {
        Refusal::SeveralAccounts => translate(
            "These payments are from several accounts, and a recurring charge belongs to one. Pick payments from the same account.",
        ),
        Refusal::NotPayments => translate("A recurring charge is made of payments only, not of income or transfers."),
        Refusal::NoConcept => {
            translate("A payment whose description has no words to recognize it by can’t be in a recurring charge.")
        }
        Refusal::AccountLeftOut => translate(
            "We only look for recurring charges in the accounts of your forecast, and this one isn’t among them.",
        ),
        Refusal::InCharge { key, name } => {
            charge_key = Some(key);
            translate("There is already a recurring charge with this description: “:name”.").replace(":name", &name)
        }
    };
    let mut errors = InvalidInput::new();
    // First, as the first error is the response's message too.
    errors.add("transaction_ids", message);
    if let Some(key) = charge_key {
        errors.add("charge_key", key);
    }

    errors.into()
}

/// What the form proposes for a charge with the transactions. It writes nothing.
pub async fn preview(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<PreviewRecurringCharge>,
) -> laravel::Result<Json<Proposal>> {
    let space_id = user.active_space().await?.id;
    let transactions = picked(&user, space_id, form.transaction_ids).await?;

    recurring_created::propose(&user, space_id, &transactions)
        .await?
        .map(Json)
        .map_err(refused)
}

pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<StoreRecurringCharge>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let space_id = user.active_space().await?.id;
    let transactions = picked(&user, space_id, form.transaction_ids).await?;
    let fields = ChargeFields {
        name: form.name,
        frequency: form.frequency,
        amount: form.amount,
        next_charge_on: form.next_charge_on,
        last_charged_on: form.last_charged_on,
        kind: form.kind,
    };
    recurring_created::create(&user, space_id, &transactions, &fields)
        .await?
        .map_err(refused)?;

    Ok(back(&request))
}

/// The charge the key names: a 404 for one the user didn't create.
async fn created(user: &User, space_id: Uuid, key: &str) -> laravel::Result<ForecastRecurringCharge> {
    if !is_charge_key(key) {
        return Err(laravel::abort(404));
    }

    recurring_created::find(user.id, space_id, key)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Params(key): Params<String>,
    input: ValidRequest<UpdateRecurringCharge>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let space_id = user.active_space().await?.id;
    let mut charge = created(&user, space_id, &key).await?;
    let fields = ChargeFields {
        name: form.name,
        frequency: form.frequency,
        amount: form.amount,
        next_charge_on: form.next_charge_on,
        last_charged_on: form.last_charged_on,
        kind: form.kind,
    };
    recurring_created::update(&user, space_id, &mut charge, fields).await?;

    Ok(back(&request))
}

pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    Params(key): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    let charge = created(&user, space_id, &key).await?;
    recurring_created::delete(user.id, space_id, charge).await?;

    Ok(back(&request))
}
