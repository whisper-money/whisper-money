//! `App\Http\Controllers\Settings\ChartColorSchemeController`: the palette the charts are drawn in.

use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::enums::ChartColorScheme;
use crate::http::redirects::back;
use crate::models::{User, UserSetting};

// @parity form-request:App\Http\Requests\Settings\UpdateChartColorSchemeRequest
#[laravel::input(fills = UserSetting)]
#[validate(anyone)]
pub struct ChartColorSchemeUpdate {
    #[validate(required, invalid = "The selected chart color scheme is invalid.")]
    chart_color_scheme: ChartColorScheme,
}

// @parity route:PATCH /settings/chart-color-scheme
pub async fn update(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<ChartColorSchemeUpdate>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    UserSetting::update_or_create(UserSetting::user_id.eq(user.id), form).await?;

    Ok(back(&request))
}
