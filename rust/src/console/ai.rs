//! The AI commands: `CategorizeBackfillCommand`, `DeleteAiConsentCommand`,
//! `SendAiConsentFollowUpEmailsCommand` and `SuggestRulesCommand`; `EvaluateCategorizationCommand`
//! is in [`super::ai_eval`].

use std::collections::HashMap;

use laravel::console::{Console, command, escape_markup};
use laravel::model::create;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use serde_json::Value;

use crate::config::ai::AiCategorization;
use crate::config::mail::DripEmails;
use crate::enums::{RuleOrigin, SuggestionRunStatus};
use crate::jobs::drip::SendAiConsentFollowUpEmailJob;
use crate::models::concerns::SoftDeletes;
use crate::models::{AiConsent, AutomationRule, Category, RuleSuggestion, SuggestionRun, Transaction, User};
use crate::services::ai::rule_suggestions::guard::{self, Target};
use crate::services::ai::rule_suggestions::{self, aggregator, availability, generator};
use crate::services::ai::{categorization, gate};
use crate::support::{json_encoding, loose_casts, strings};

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
    let Some(user) = user_by_email_or_id(&user).await? else {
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

/// The user an argument names, by email first and then by id (`resolveUser()`).
pub(super) async fn user_by_email_or_id(identifier: &str) -> laravel::Result<Option<User>> {
    if let Some(user) = User::first_where(User::email.eq(identifier) & User::not_deleted()).await? {
        return Ok(Some(user));
    }

    match identifier.parse::<Uuid>() {
        Ok(id) => User::first_where(User::id.eq(id) & User::not_deleted()).await,
        Err(_) => Ok(None),
    }
}

/// Generate AI rule suggestions for a user and print what each stage produces
// @parity command:ai:suggest-rules
#[command("ai:suggest-rules")]
pub async fn suggest_rules(
    /// User id or email
    user: String,
    /// Run through the real pipeline and store a SuggestionRun instead of a dry run
    #[arg(long)]
    persist: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(user) = user_by_email_or_id(&user).await? else {
        console.error("User not found.");
        return Ok(1);
    };

    console.markup(format!(
        "User: <fg=green>{}</> ({})",
        escape_markup(&user.email),
        user.id
    ));
    console.line(format!(
        "Transactions: {}  ·  eligible: {}  ·  throttled: {}",
        availability::transaction_count(user.id).await?,
        yes_no(availability::is_eligible(user.id).await?),
        yes_no(availability::is_throttled(user.id).await?),
    ));
    console.new_line();

    if persist {
        persisted_suggestions(&user, console).await
    } else {
        dry_run_suggestions(&user, console).await
    }
}

pub(super) const fn yes_no(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}

async fn dry_run_suggestions(user: &User, console: &mut Console) -> laravel::Result<u8> {
    let groups = aggregator::groups_for(user.id).await?;
    if groups.is_empty() {
        console.warn("No transaction groups to suggest from (need uncategorized, server-readable transactions).");
        return Ok(0);
    }

    console.info(format!("{} transaction group(s) sent to the model", groups.len()));
    console.table(
        ["Key", "Field", "Count", "Direction", "Avg", "Samples"],
        groups.iter().map(|group| {
            let samples: Vec<&str> = group["samples"]
                .as_array()
                .map(|samples| samples.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            [
                cell(&group["key"]),
                cell(&group["field"]),
                cell(&group["count"]),
                cell(&group["direction"]),
                cell(&group["avg_amount"]),
                strings::limit(&samples.join(" | "), 50, "..."),
            ]
        }),
    );

    let categories = aggregator::category_options(user.id).await?;
    let paths: HashMap<&str, &str> = categories
        .iter()
        .filter_map(|category| Some((category["id"].as_str()?, category["path"].as_str()?)))
        .collect();
    let raw = match generator::generate(&groups, &categories).await {
        Ok(raw) => raw,
        Err(error) => {
            console.error(format!("Model call failed: {error}"));
            return Ok(1);
        }
    };
    console.info(format!("{} raw suggestion(s) returned by the model", raw.len()));
    console.table(
        ["Group", "Field", "Op", "Token", "Category", "Confidence"],
        raw.iter().map(|suggestion| {
            [
                cell(&suggestion["group_key"]),
                cell(&suggestion["match_field"]),
                cell(&suggestion["match_operator"]),
                cell(&suggestion["match_token"]),
                raw_category(suggestion, &paths),
                cell(&suggestion["confidence"]),
            ]
        }),
    );

    let validated = guard::validate(user.id, &raw, &categories).await?;
    console.info(format!("{} suggestion(s) survived the guards", validated.len()));
    console.table(
        ["Field", "Op", "Token", "Category", "Confidence", "Matches"],
        validated.iter().map(|suggestion| {
            let category = match &suggestion.target {
                Target::Existing(category_id) => {
                    let id = category_id.to_string();
                    paths.get(id.as_str()).map_or(id, |path| (*path).to_owned())
                }
                Target::New { name, direction } => format!("NEW: {name} ({direction})"),
            };
            [
                suggestion.field.column().to_owned(),
                suggestion.operator.name().to_owned(),
                suggestion.token.clone(),
                category,
                cell(&serde_json::json!(suggestion.confidence)),
                suggestion.group_size.to_string(),
            ]
        }),
    );

    console.new_line();
    console.markup("<fg=yellow>Dry run — nothing was saved. Use --persist to store a SuggestionRun.</>");

    Ok(0)
}

async fn persisted_suggestions(user: &User, console: &mut Console) -> laravel::Result<u8> {
    let run = create!(SuggestionRun {
        user_id: user.id,
        status: SuggestionRunStatus::Pending,
    })
    .await?;
    let run = rule_suggestions::run(run).await?;
    console.info(format!(
        "Run {} finished with status: {}",
        run.id,
        serde_json::to_value(run.status)?.as_str().unwrap_or_default()
    ));
    if let Some(error) = run.error.as_deref().filter(|error| !error.is_empty()) {
        console.error(error);
        return Ok(1);
    }

    let suggestions = RuleSuggestion::query()
        .filter(RuleSuggestion::suggestion_run_id.eq(run.id))
        .get()
        .await?;
    if suggestions.is_empty() {
        console.warn("No suggestions were produced.");
        return Ok(0);
    }

    // A category deleted since leaves its cell blank, where PHP's `proposedCategory->name` throws.
    let names: HashMap<Uuid, String> = Category::query()
        .filter(Category::user_id.eq(user.id) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id, category.name))
        .collect();
    console.table(
        ["Field", "Op", "Token", "Category", "Confidence", "Matches"],
        suggestions.iter().map(|suggestion| {
            let category = match (suggestion.proposed_category_id, &suggestion.new_category_name) {
                (Some(category_id), _) => names.get(&category_id).cloned().unwrap_or_default(),
                (None, Some(name)) => format!("NEW: {name}"),
                (None, None) => "—".to_owned(),
            };
            [
                suggestion.match_field.clone(),
                suggestion.match_operator.clone(),
                suggestion.match_token.clone(),
                category,
                // The model casts it to a float: `0.950` prints as `0.95`.
                cell(&serde_json::json!(
                    suggestion.confidence.to_string().parse::<f64>().unwrap_or_default()
                )),
                suggestion.group_size.to_string(),
            ]
        }),
    );

    Ok(0)
}

/// A value in a table cell, as PHP prints it (`-10.0` is `-10`).
fn cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => json_encoding::encode(other),
    }
}

/// `describeRawCategory()`: the path of the category the model named, or the id it gave, or the
/// new category it proposed.
fn raw_category(suggestion: &Value, paths: &HashMap<&str, &str>) -> String {
    if let Some(id) = filled(&suggestion["category_id"]) {
        return paths.get(id.as_str()).map_or(id, |path| (*path).to_owned());
    }

    filled(&suggestion["new_category_name"]).map_or_else(|| "—".to_owned(), |name| format!("NEW: {name}"))
}

/// Laravel's `filled()` on an answer's value, as the string PHP interpolates.
fn filled(value: &Value) -> Option<String> {
    match value {
        Value::Null | Value::Array(_) | Value::Object(_) => None,
        Value::String(text) if strings::trim(text).is_empty() => None,
        other => loose_casts::string(other),
    }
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
