//! The concepts of a recurring charge: linking a transaction's to it and taking one out.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{ValidRequest, invalid};

use super::recurring_charges::{ChargeKey, charge};
use super::scope;
use crate::enums::RecurringLinkSource;
use crate::http::handlers::translate;
use crate::http::redirects::back;
use crate::models::{ForecastRecurringLink, Transaction, User};
use crate::services::forecast::recurring_links::{self, Concept, RecurringLinks};

#[laravel::input]
#[validate(authenticated)]
pub struct LinkRecurringConcept {
    /// The charge's key.
    #[validate(required, string, ChargeKey)]
    key: String,
    /// A transaction of the charge's account, whose concept is linked.
    #[validate(required, uuid)]
    transaction_id: Uuid,
}

/// Links a transaction's concept to a charge: its payments, and the ones to come, are the charge's.
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<LinkRecurringConcept>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let space_id = user.active_space().await?.id;
    // A page from before the charge was linked to another still names it by its own key.
    let links = RecurringLinks::of_space(user.id, space_id).await?;
    let charge = charge(&user, space_id, links.root_key(&form.key)).await?;
    let transaction = Transaction::find(form.transaction_id)
        .await?
        .filter(|transaction| transaction.account_id == charge.account_id)
        .ok_or_else(|| laravel::abort(404))?;
    scope::owned_transaction(&user, space_id, &transaction).await?;

    let Some(original) = charge.concept() else {
        invalid!(key => translate("This charge's transactions have no description to recognize them by, so no others can be added to it."));
    };
    let Some(concept) = Concept::of(&transaction) else {
        invalid!(transaction_id => translate("Only a payment with a description can be added to a recurring charge."));
    };
    if !recurring_links::link(&user, space_id, &original, &concept, RecurringLinkSource::User).await? {
        invalid!(transaction_id => translate("With these transactions the charge would no longer repeat on a schedule, so they can't be added to it."));
    }

    Ok(back(&request))
}

/// Takes a linked concept out of its charge.
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    mut link: ForecastRecurringLink,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    if link.user_id != user.id || link.space_id != Some(space_id) {
        return Err(laravel::abort(404));
    }
    recurring_links::unlink(&mut link).await?;

    Ok(back(&request))
}
