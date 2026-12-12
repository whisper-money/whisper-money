//! The AI commands: `CategorizeBackfillCommand`, `DeleteAiConsentCommand` and
//! `SendAiConsentFollowUpEmailsCommand`.

use laravel::console::{Console, command};
use laravel::str::Uuid;
use laravel::time::ToSpan;

use crate::config::ai::AiCategorization;
use crate::config::mail::DripEmails;
use crate::enums::RuleOrigin;
use crate::jobs::drip::SendAiConsentFollowUpEmailJob;
use crate::models::concerns::SoftDeletes;
use crate::models::{AiConsent, AutomationRule, Transaction, User};
use crate::services::ai::{categorization, gate};

/// Consent given more than this many days after sign-up is a deliberate opt-in, after the
/// onboarding: the audience of the follow-up.
const ONBOARDING_GRACE_DAYS: i64 = 3;

/// Categorize a user's existing uncategorized transactions with AI (explicit, opt-in backfill)
// @parity command:ai:categorize-backfill
#[command("ai:categorize-backfill")]
pub async fn categorize_backfill(
    /// User id or email
    user: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let found = match User::first_where(User::email.eq(&user)).await? {
        Some(found) => Some(found),
        None => match user.parse::<Uuid>() {
            Ok(id) => User::find(id).await?,
            Err(_) => None,
        },
    };
    let Some(user) = found else {
        console.error("User not found.");
        return Ok(1);
    };
    if !gate::categorization_allows(&user).await? {
        console.warn("User is not eligible (needs the feature enabled, a pro plan and active AI consent).");
        return Ok(1);
    }

    // A fixed snapshot of ids, so a transaction left blank below the confidence bar is never sent
    // again on a later chunk.
    let pending_ids: Vec<Uuid> = Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::category_id.is_null() & Transaction::not_deleted())
        .pluck(Transaction::id)
        .await?;
    if pending_ids.is_empty() {
        console.info("No uncategorized transactions to backfill.");
        return Ok(0);
    }

    let rules_before = ai_rule_count(user.id).await?;
    let batch_size = usize::try_from(laravel::config().section::<AiCategorization>().group_batch_size)
        .unwrap_or(1)
        .max(1);
    let chunks: Vec<Vec<Uuid>> = pending_ids.chunks(batch_size).map(<[Uuid]>::to_vec).collect();
    let mut applied = 0;
    let mut progress = console.progress(chunks.len() as u64, "")?;
    for chunk_ids in chunks {
        let chunk = Transaction::query()
            .filter(Transaction::id.is_in(chunk_ids) & Transaction::not_deleted())
            .get()
            .await?;
        let outcomes = categorization::run(&user, chunk).await?;
        applied += outcomes.iter().filter(|outcome| outcome.applied).count();
        progress.advance(1);
    }
    progress.finish("")?;

    console.new_line();
    console.info(format!(
        "Backfill complete: {applied} transaction(s) categorized, {} AI rule(s) learned.",
        ai_rule_count(user.id).await? - rules_before,
    ));

    Ok(0)
}

async fn ai_rule_count(user_id: Uuid) -> laravel::Result<i64> {
    let count = AutomationRule::query()
        .filter(
            AutomationRule::user_id.eq(user_id)
                & AutomationRule::origin.eq(RuleOrigin::Ai)
                & AutomationRule::not_deleted(),
        )
        .count()
        .await?;

    Ok(i64::try_from(count)?)
}

/// Delete a user's AI consent records, as if they had never granted it
// @parity command:ai:delete-consent
#[command("ai:delete-consent")]
pub async fn delete_ai_consent(
    /// The email address of the user whose AI consent to delete
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(user) = User::first_where(User::email.eq(&email)).await? else {
        console.error(format!("User with email '{email}' not found."));
        return Ok(1);
    };

    let deleted = AiConsent::query()
        .filter(AiConsent::user_id.eq(user.id))
        .delete()
        .await?;
    if deleted == 0 {
        console.info(format!("User '{email}' has no AI consent on record. Nothing to do."));
        return Ok(0);
    }

    console.info(format!(
        "Deleted AI consent for '{email}' ({deleted} record(s)). It's now as if they had never granted it."
    ));

    Ok(0)
}

/// Queue the AI consent follow-up email for users who opted into AI two days ago, outside of onboarding
// @parity command:email:ai-consent-follow-up
#[command("email:ai-consent-follow-up")]
pub async fn send_ai_consent_follow_up_emails(console: &mut Console) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let accepted_two_days_ago = AiConsent::active(AiConsent::SCOPE_FINANCE).await?
        & AiConsent::accepted_on(laravel::now().date().yesterday()?.yesterday()?);
    let mut queued = 0;
    // `chunkById(100)` by hand: the framework's `chunk_by_id` pages integer keys only, and these are UUIDs.
    let mut after: Option<Uuid> = None;
    loop {
        let page = after.map_or_else(
            || accepted_two_days_ago.clone(),
            |id| accepted_two_days_ago.clone() & AiConsent::id.gt(id),
        );
        let consents = AiConsent::query()
            .filter(page)
            .with(AiConsent::user)
            .order_by(AiConsent::id)
            .limit(100)
            .get()
            .await?;
        let Some(last) = consents.last() else {
            break;
        };
        after = Some(last.id);

        for consent in consents {
            // A user gone (soft-deleted) since the consent isn't loaded, as PHP's `with('user')` gives null.
            let Some(user) = consent.user.try_loaded().cloned() else {
                continue;
            };
            let Some(created_at) = user.created_at else {
                continue;
            };
            // `addDays(3)` on a UTC timestamp: three days are 72 hours.
            if consent.accepted_at <= created_at + (ONBOARDING_GRACE_DAYS * 24).hours() {
                continue;
            }

            SendAiConsentFollowUpEmailJob { user }.dispatch().await?;
            queued += 1;
        }
    }

    console.info(format!("Queued {queued} AI consent follow-up email(s)."));

    Ok(())
}
