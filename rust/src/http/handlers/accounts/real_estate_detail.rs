//! `RealEstateDetailController`: editing a property's detail from its page.

use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::actions::account_details::RealEstateDetailFields;
use crate::models::{Account, AccountPolicy, User};

/// Writes what the form sends, a null clearing its field, and goes back to the property's page.
/// An account without a detail has nothing to edit.
// @parity route:PATCH /accounts/{account}/real-estate-detail
pub async fn update(
    Authenticated(user): Authenticated<User>,
    account: Account,
    input: ValidRequest<RealEstateDetailFields>,
) -> laravel::Result<Redirect> {
    let (fields, _) = input.into_parts();
    user.authorize(AccountPolicy::update, &account).await?;

    let mut detail = account.real_estate_detail().first().await?.or_abort(404)?;
    detail.update().fill(fields).await?;

    Ok(super::to_show(&account))
}
