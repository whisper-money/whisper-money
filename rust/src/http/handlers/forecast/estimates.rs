//! `App\Http\Controllers\Forecast\ForecastEstimateController`: adjusts the estimate of a category
//! (or of "Other income" / "Other spending") on one account, for one month or from it on, on its
//! side. It only changes the forecast: the budget stays as it is. Setting the same month again
//! replaces the earlier figure, and "from this month on" replaces the adjustments that started
//! later too.

use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::Value;

use super::scope::{self, MAX_AMOUNT};
use crate::enums::ForecastEstimateKind;
use crate::http::handlers::translate;
use crate::http::redirects::back;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, ForecastEstimateAdjustment, User};
use crate::rules::RawInput;
use crate::services::forecast::calendar::{horizon_end, month_from_key};
use crate::services::forecast::edit_window;

/// What `StoreForecastEstimateRequest` validates: the user's own figure for a parent category on
/// one account, for one month or from it on, on its side: income or spend. Without a category it
/// is "Other income" or "Other spending", told apart by `kind`; with one, the side is the
/// category's (a `kind` sent along must agree with it). The amount is what they expect to receive
/// or spend, positive.
struct Estimate {
    account_id: Uuid,
    category_id: Option<Uuid>,
    kind: ForecastEstimateKind,
    starts_on: Date,
    ends_on: Option<Date>,
    amount: i64,
}

// @parity form-request:App\Http\Requests\Forecast\StoreForecastEstimateRequest
async fn validated(user: &User, space_id: Uuid, body: &Value) -> laravel::Result<Estimate> {
    let included = scope::included_accounts(user.id, space_id).await?;
    let mut input = RawInput::default();

    let account_id = input
        .required("account_id", body.get("account_id"))
        .and_then(|value| scope::account(&mut input, "account_id", value, &included));
    let category_id = match scope::nullable(body, "category_id") {
        None => None,
        Some(value) => match value.as_str() {
            None => {
                input.reject("category_id", "The category id field must be a string.");
                None
            }
            Some(id) if scope::owns_category(user.id, id, true).await? => id.parse::<Uuid>().ok(),
            Some(_) => {
                input.reject("category_id", "The selected category id is invalid.");
                None
            }
        },
    };
    let has_category = scope::nullable(body, "category_id").is_some();
    let sent_kind = match scope::nullable(body, "kind") {
        Some(value) => scope::choice::<ForecastEstimateKind>(&mut input, "kind", value, &["income", "expense"]),
        None => {
            if !has_category {
                input.reject("kind", "The kind field is required when category id is not present.");
            }
            None
        }
    };
    let month = input
        .required("month", body.get("month"))
        .and_then(|value| scope::month(&mut input, "month", value));
    let amount = input
        .required("amount", body.get("amount"))
        .and_then(|value| scope::integer_between(&mut input, "amount", value, 0, MAX_AMOUNT));
    let kind_of_scope = input
        .required("scope", body.get("scope"))
        .and_then(|value| input.one_of("scope", value, &["month", "from_here"]));
    let checked = account_id.zip(month).zip(amount).zip(kind_of_scope);
    let ((((account_id, month), amount), kind_of_scope), ()) = input.validated(checked.map(|checked| (checked, ())))?;

    // The side the adjustment moves: its category's, which is where the forecast puts that money,
    // else the one sent.
    let kind = match category_id {
        None => sent_kind.unwrap_or_default(),
        Some(id) => {
            let category_type = Category::query()
                .filter(Category::id.eq(id) & Category::not_deleted())
                .value(Category::r#type)
                .await?;
            ForecastEstimateKind::for_category_type(category_type)
        }
    };
    // `after()`: both checks run, whatever the first finds.
    let mut late = RawInput::default();
    if sent_kind.is_some_and(|sent| sent != kind) {
        late.reject(
            "kind",
            &translate("This category is on the other side of the forecast."),
        );
    }
    if !edit_window::allows_month(user, &month).await? {
        late.reject("month", &translate("This month can no longer be changed."));
    }
    late.validated(Some(()))?;
    let starts_on = month_from_key(&month);

    Ok(Estimate {
        account_id,
        category_id,
        kind,
        starts_on,
        ends_on: (kind_of_scope == "month").then(|| horizon_end(starts_on, 1)),
        amount,
    })
}

/// Sets the estimate of a category, or of "Other", for a month or from it on.
// @parity route:POST /forecast/estimates
pub async fn store(Authenticated(mut user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let body = scope::body(&request)?;
    let space_id = user.active_space().await?.id;
    let estimate = validated(&user, space_id, &body).await?;
    let bucket = ForecastEstimateAdjustment::user_id.eq(user.id)
        & ForecastEstimateAdjustment::space_id.eq(Some(space_id))
        & ForecastEstimateAdjustment::account_id.eq(estimate.account_id)
        & ForecastEstimateAdjustment::category_id.eq(estimate.category_id)
        & ForecastEstimateAdjustment::kind.eq(estimate.kind);

    db::transaction(async |_| {
        if estimate.ends_on.is_none() {
            ForecastEstimateAdjustment::query()
                .filter(bucket.clone() & ForecastEstimateAdjustment::starts_on.gt(estimate.starts_on))
                .delete()
                .await?;
        }
        ForecastEstimateAdjustment::update_or_create(
            bucket.clone() & ForecastEstimateAdjustment::starts_on.eq(estimate.starts_on),
            create!(ForecastEstimateAdjustment {
                ends_on: estimate.ends_on,
                amount: estimate.amount,
                ..
            }),
        )
        .await?;

        Ok(())
    })
    .await?;

    Ok(back(&request))
}
