//! `App\Http\Controllers\OnboardingImportLinkController`: "send me a link to import from my
//! computer", the way out of the import step for someone on a phone.

use laravel::mail;
use laravel::prelude::*;
use laravel::session::Session;
use laravel::validation::Valid;

use super::manual_account;
use crate::mail::OnboardingImportLinkEmail;
use crate::models::{Account, User};

/// The flash key the landing leaves for the page it redirects to.
pub const FLASH_KEY: &str = "import_link_account_id";

/// `SendOnboardingImportLinkRequest`.
// @parity form-request:App\Http\Requests\SendOnboardingImportLinkRequest
#[laravel::input]
#[validate(anyone)]
pub struct ImportLinkRequest {
    #[validate(required, uuid)]
    account_id: String,
}

/// Emails the user a link back to the import for one of their accounts.
// @parity route:POST /onboarding/import-link
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<ImportLinkRequest>,
) -> laravel::Result<StatusCode> {
    let account = manual_account(&user, &form.account_id).await?;

    mail::to((user.email.as_str(), user.name.as_str()))
        .queue(OnboardingImportLinkEmail::new(user.clone(), account)?)
        .on_queue("emails")
        .await?;

    Ok(StatusCode::ACCEPTED)
}

/// Where the emailed link lands: the onboarding's import step while the onboarding isn't finished,
/// the app's importer once it is. The account travels in the session, not in the URL of the page
/// the user ends up on, and only while it can still take a file: archived or connected to a bank
/// since, the import asks which account instead.
// @parity route:GET /onboarding/import-link/{account}
pub async fn show(
    Authenticated(user): Authenticated<User>,
    session: Session,
    account: Account,
) -> laravel::Result<Redirect> {
    // A link forwarded to, or opened by, somebody else's session.
    if account.user_id != user.id {
        laravel::abort!(404);
    }

    if account.accepts_manual_movements() {
        session.flash(FLASH_KEY, account.id.to_string());
    }

    Ok(Redirect::to(if user.is_onboarded() {
        laravel::url::to("/transactions")
    } else {
        laravel::url::to("/onboarding?step=import-transactions")
    }))
}
