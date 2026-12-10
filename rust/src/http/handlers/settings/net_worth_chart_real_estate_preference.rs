//! `App\Http\Controllers\Settings\NetWorthChartRealEstatePreferenceController`: whether the net
//! worth chart counts real estate.

use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::http::redirects::back;
use crate::models::{User, UserSetting};

// @parity form-request:App\Http\Requests\Settings\UpdateNetWorthChartRealEstatePreferenceRequest
#[laravel::input(fills = UserSetting)]
#[validate(anyone)]
pub struct RealEstatePreferenceUpdate {
    #[validate(required)]
    include_real_estate_in_net_worth_chart: bool,
}

// @parity route:PATCH /settings/net-worth-chart-real-estate-preference
pub async fn update(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<RealEstatePreferenceUpdate>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    UserSetting::update_or_create(UserSetting::user_id.eq(user.id), form).await?;

    Ok(back(&request))
}
