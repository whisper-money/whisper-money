//! `App\Http\Controllers\Settings\BankController`: the bank picker's search, and the banks a user
//! adds for themselves.

use laravel::db;
use laravel::http::UploadedFile;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{Field, RuleError, ValidationRule};
use serde_json::json;

use crate::models::concerns::SoftDeletes;
use crate::models::{Bank, User};
use crate::services::banking::bank_logo;

/// The largest side a bank logo may have, in pixels.
const MAX_LOGO_SIDE: usize = 500;

#[laravel::query]
pub struct BankSearch {
    #[default]
    search: String,
}

/// `StoreBankRequest`.
// @parity form-request:App\Http\Requests\Settings\StoreBankRequest
#[laravel::input]
#[validate(authenticated)]
pub struct StoreBank {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(
        image,
        mimes("png", "jpg", "jpeg", "webp"),
        max_kilobytes(500).message("The logo must not be larger than 500KB."),
        SquareLogo
    )]
    logo: Option<UploadedFile>,
}

/// The public banks and the user's own whose name holds the search, the exact match first, then
/// those it starts, then the rest, each by name.
// @parity route:GET /settings/banks
pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(search): Query<BankSearch>,
) -> laravel::Result<Json<serde_json::Value>> {
    let search = search.search.trim();
    let mut banks = Bank::query().filter(Bank::available_for(&user) & Bank::not_deleted());

    if !search.is_empty() {
        let pattern = format!("%{search}%");
        let prefix = format!("{search}%");
        banks = banks.filter(db::raw!("name like {pattern}")).order_by(db::raw!(
            "case when name = {search} then 0 when name like {prefix} then 1 else 2 end"
        ));
    }

    let banks = banks.order_by(Bank::name).get().await?;

    Ok(Json(json!({ "data": banks })))
}

/// Adds a bank only the user sees, with the logo they upload on the public disk.
// @parity route:POST /settings/banks
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<StoreBank>,
) -> laravel::Result<Json<Bank>> {
    let logo = match &form.logo {
        Some(logo) => {
            let path = logo.store("banks/logos").disk("public").await?;
            Some(bank_logo::uploaded_url(&path).await?)
        }
        None => None,
    };

    let bank = create!(Bank {
        name: form.name,
        user_id: user.id,
        logo: logo,
    })
    .await?;

    Ok(Json(bank))
}

/// `dimensions:max_width=500,max_height=500,ratio=1`, with the PHP request's message.
struct SquareLogo;

impl ValidationRule for SquareLogo {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let Some(file) = field.value.and_then(|value| value.as_file()) else {
            return Ok(());
        };

        match imagesize::size(file.path()) {
            Ok(size) if size.width == size.height && size.width <= MAX_LOGO_SIDE => Ok(()),
            _ => Err(field.reject("The logo must be square and no larger than 500x500 pixels.")),
        }
    }
}
