//! Whether the net worth chart counts loans.

use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::http::redirects::back;
use crate::models::{User, UserSetting};

#[laravel::input(fills = UserSetting)]
#[validate(anyone)]
pub struct LoanPreferenceUpdate {
    #[validate(required)]
    include_loans_in_net_worth_chart: bool,
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<LoanPreferenceUpdate>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    UserSetting::update_or_create(UserSetting::user_id.eq(user.id), form).await?;

    Ok(back(&request))
}
