//! `App\Http\Controllers\SubscriptionMonthlySwitchController`: "Keep yearly" on the billing page, which
//! takes back a switch to monthly while the renewal it happens on is still to come.

use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::actions::subscriptions;
use crate::http::handlers::translate;
use crate::models::User;

// @parity route:DELETE /settings/billing/monthly-switch
pub async fn destroy(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    let scheduled = user
        .default_subscription()
        .await?
        .filter(|subscription| subscription.has_scheduled_monthly_switch());
    let Some((mut subscription, renewal)) = scheduled.and_then(|subscription| {
        let renewal = subscription.switches_to_monthly_at?;
        Some((subscription, renewal))
    }) else {
        return Ok(back_with_error("There is no switch to monthly to undo on this plan."));
    };
    if user.cannot_use_stripe().await? {
        return Ok(back_with_error("There is no switch to monthly to undo on this plan."));
    }

    if let Err(error) = subscriptions::release_monthly_switch(&mut subscription).await {
        subscriptions::report_stripe_error(error)?;

        return Ok(back_with_error(
            "We could not update your plan. Please try again in a few minutes.",
        ));
    }

    Ok(Redirect::back()
        .with(
            "success",
            translate("Your plan stays yearly. It renews on :date as usual.")
                .replace(":date", &user.local_date(renewal)),
        )
        .into_response())
}

fn back_with_error(message: &str) -> Response {
    Redirect::back()
        .with_errors(InvalidInput::new().with("monthlySwitch", translate(message)))
        .into_response()
}
