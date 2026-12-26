//! The onboarding (`/onboarding/*`): the ports of the PHP tests the parity driver can't run against
//! the Rust server.

use app::enums::AccountType;
use app::mail::OnboardingImportLinkEmail;
use app::models::{Account, Label, Transaction, User};
use laravel::mail;
use laravel::testing::prelude::*;

/// `OnboardingGuestAccessTest`'s "sends a guest to register from an onboarding step": the steps
/// that save as a form redirect a guest like any page.
#[laravel::test]
async fn a_guest_is_sent_to_register_from_an_onboarding_step(app: Application) -> laravel::Result<()> {
    app.post("/onboarding/answers")
        .form([("goal", "debt")])
        .await
        .assert_redirect_to(laravel::url::to("/register"));
    app.patch("/onboarding/currency")
        .form([("currency_code", "EUR")])
        .await
        .assert_redirect_to(laravel::url::to("/register"));

    Ok(())
}

/// `OnboardingGuestAccessTest`'s "answers a guest with 401 on an onboarding JSON endpoint": the steps
/// the screen reads as JSON get a JSON refusal rather than a redirect.
#[laravel::test]
async fn a_guest_is_answered_with_401_on_an_onboarding_json_endpoint(app: Application) -> laravel::Result<()> {
    for path in ["/onboarding/reveal", "/onboarding/summary", "/onboarding/sync-status"] {
        app.get(path)
            .header("Accept", "application/json")
            .await
            .assert_unauthorized();
    }
    app.post("/onboarding/target")
        .json(serde_json::json!({ "amount": 20000, "warn": true }))
        .await
        .assert_unauthorized();

    Ok(())
}

/// `OnboardingImportLinkTest`'s "puts a signed link to that account in the email, and nothing about
/// the user in it".
#[laravel::test]
async fn the_import_link_email_holds_a_signed_link_to_the_account_and_nothing_about_the_user(
    app: Application,
) -> laravel::Result<()> {
    let user = User::factory()
        .not_onboarded()
        .state(|user, _| user.name("Ana"))
        .create()
        .await?;
    let account = Account::factory()
        .of_type(AccountType::Checking)
        .state(move |account, _| account.user_id(user.id).name("Joint account"))
        .create()
        .await?;
    let fake = mail::fake();

    app.post("/onboarding/import-link")
        .acting_as(&user)
        .json(serde_json::json!({ "account_id": account.id }))
        .await
        .assert_status(202);

    fake.assert_queued_where::<OnboardingImportLinkEmail>(|queued| {
        let text = queued.text().unwrap_or_default();
        let url = queued.mailable().url();

        queued.queue() == "emails"
            && queued.has_to(&user.email)
            && text.contains("Import your history from your computer")
            && !text.contains("Joint account")
            && url.contains("/onboarding/import-link/")
            && url.contains(&account.id.to_string())
            && url.contains("signature=")
            && !url.contains(&user.email)
    });

    Ok(())
}

/// `TransactionWriter::create()` asks `ArchivedLabelGuard`: an "Estimate" label the user archived
/// is never added anew, so the step answers 422 and the month already typed stays.
#[laravel::test]
async fn quick_expenses_refuse_an_archived_estimate_label(app: Application) -> laravel::Result<()> {
    let user = User::factory().not_onboarded().create().await?;
    let account = Account::factory()
        .of_type(AccountType::Checking)
        .state(move |account, _| account.user_id(user.id))
        .create()
        .await?;
    Label::factory()
        .estimate()
        .archived()
        .state(move |label, _| label.user_id(user.id).space_id(account.space_id))
        .create()
        .await?;

    app.post("/onboarding/quick-expenses")
        .acting_as(&user)
        .json(serde_json::json!({
            "account_id": account.id,
            "expenses": [{ "kind": "rent", "amount": 90000 }],
        }))
        .await
        .assert_status(422)
        .assert_invalid(&["label_ids"]);

    assert_eq!(Transaction::query().count().await?, 0);

    Ok(())
}
