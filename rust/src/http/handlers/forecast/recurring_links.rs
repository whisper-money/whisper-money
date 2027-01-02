//! The concepts of a recurring charge: linking a transaction's to it and taking one out.

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{ValidRequest, invalid};

use super::recurring_charges::ChargeKey;
use super::scope;
use crate::enums::RecurringLinkSource;
use crate::http::handlers::translate;
use crate::http::redirects::back;
use crate::models::{ForecastRecurringLink, Transaction, User};
use crate::services::forecast::recurring;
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

impl LinkRecurringConcept {
    /// The charge the key names and the transaction's concept: a 404 when either isn't the user's in
    /// the space, or they are of different accounts.
    async fn concepts(&self, user: &User, space_id: Uuid) -> laravel::Result<(Concept, Concept)> {
        // A page from before the charge was linked to another still names it by its own key.
        let links = RecurringLinks::of_space(user.id, space_id).await?;
        let key = links.root_key(&self.key);
        let original = match recurring::find(user, space_id, key).await? {
            Some(charge) => charge.concept(),
            // Out of the list since its last concept was unlinked, which can be undone, or since it
            // stopped arriving, which is what a suggestion may be about and a transaction's picker lists.
            None => match recurring_links::once_linked_charge(user.id, space_id, key).await? {
                Some(charge) => Some(charge),
                None => match recurring::suggested_charge(user, space_id, key).await? {
                    Some(charge) => Some(charge),
                    None => recurring::find_recent(user, space_id, key)
                        .await?
                        .ok_or_else(|| laravel::abort(404))?
                        .concept(),
                },
            },
        };
        let Some(original) = original else {
            invalid!(key => translate("This charge's transactions have no description to recognize them by, so no others can be added to it."));
        };
        let transaction = Transaction::find(self.transaction_id)
            .await?
            .filter(|transaction| transaction.account_id == original.account_id)
            .ok_or_else(|| laravel::abort(404))?;
        scope::owned_transaction(user, space_id, &transaction).await?;
        let Some(concept) = Concept::of(&transaction) else {
            invalid!(transaction_id => translate("Only a payment with a description can be added to a recurring charge."));
        };

        Ok((original, concept))
    }
}

/// Links a transaction's concept to a charge: its payments, and the ones to come, are the charge's.
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<LinkRecurringConcept>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let space_id = user.active_space().await?.id;
    let (original, concept) = form.concepts(&user, space_id).await?;
    if !recurring_links::link(&user, space_id, &original, &concept, RecurringLinkSource::User).await? {
        invalid!(transaction_id => translate("With these transactions the charge would no longer repeat on a schedule, so they can't be added to it."));
    }

    Ok(back(&request))
}

/// Says a suggested transaction's concept isn't the charge's, so it isn't proposed again.
pub async fn reject(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<LinkRecurringConcept>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let space_id = user.active_space().await?.id;
    let (original, concept) = form.concepts(&user, space_id).await?;
    recurring_links::reject(user.id, space_id, &original, &concept).await?;

    Ok(back(&request))
}

#[laravel::query]
pub struct UnlinkQuery {
    /// The link the concept had before this one, to put back in its place.
    restore: Option<Uuid>,
}

/// Takes a linked concept out of its charge.
pub async fn destroy(
    Authenticated(mut user): Authenticated<User>,
    mut link: ForecastRecurringLink,
    Query(query): Query<UnlinkQuery>,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    if link.user_id != user.id || link.space_id != Some(space_id) {
        return Err(laravel::abort(404));
    }
    match query.restore {
        Some(previous) if !recurring_links::move_back(&link, previous).await? => return Err(laravel::abort(404)),
        Some(_) => {}
        None => recurring_links::unlink(&mut link).await?,
    }

    Ok(back(&request))
}
