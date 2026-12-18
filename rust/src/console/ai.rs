//! The AI commands: `CategorizeBackfillCommand`, `DeleteAiConsentCommand`,
//! `SendAiConsentFollowUpEmailsCommand`, `SuggestRulesCommand` and `EvaluateCategorizationCommand`.

use std::collections::HashMap;

use laravel::console::{Console, command, escape_markup};
use laravel::model::create;
use laravel::storage;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use serde_json::Value;

use crate::config::ai::{AiCategorization, TypeSafe};
use crate::config::mail::DripEmails;
use crate::enums::{RuleOrigin, SuggestionRunStatus};
use crate::jobs::drip::SendAiConsentFollowUpEmailJob;
use crate::models::concerns::SoftDeletes;
use crate::models::{AiConsent, AutomationRule, Category, RuleSuggestion, SuggestionRun, Transaction, User};
use crate::services::ai::rule_suggestions::guard::{self, Target};
use crate::services::ai::rule_suggestions::{self, aggregator, availability, generator};
use crate::services::ai::{categorization, evaluation, gate};
use crate::support::{money, php_json, php_str, php_value};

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
async fn user_by_email_or_id(identifier: &str) -> laravel::Result<Option<User>> {
    if let Some(user) = User::first_where(User::email.eq(identifier)).await? {
        return Ok(Some(user));
    }

    match identifier.parse::<Uuid>() {
        Ok(id) => User::find(id).await,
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

const fn yes_no(flag: bool) -> &'static str {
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
                php_str::limit(&samples.join(" | "), 50, "..."),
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
        other => php_json::encode(other),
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
        Value::String(text) if php_str::trim(text).is_empty() => None,
        other => php_value::string(other),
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

/// Confidence ranges for the calibration table, as `[from, to)`.
const CALIBRATION_BUCKETS: [(f64, f64); 5] = [(0.0, 0.5), (0.5, 0.7), (0.7, 0.85), (0.85, 0.95), (0.95, 1.01)];

/// Evaluate the AI categorization backends against hand-categorized transactions
///
/// Compares them on the same sample: accuracy, calibration, latency and cost. Meant for a local
/// copy of prod; nothing is written to the database.
// @parity command:ai:categorization-eval
#[command("ai:categorization-eval")]
pub async fn categorization_eval(
    /// Backends to evaluate: gemini, jev (default: both)
    #[arg(long)]
    backend: Vec<String>,
    /// Transactions to evaluate
    #[arg(long, default_value_t = 300)]
    sample: i64,
    /// Most transactions taken from a single user
    #[arg(long = "per-user", default_value_t = 20)]
    per_user: i64,
    /// Seed for a reproducible sample
    #[arg(long)]
    seed: Option<i64>,
    /// Only sample this user (id or email)
    #[arg(long)]
    user: Option<String>,
    /// Gemini model to use instead of ai_categorization.model
    #[arg(long = "gemini-model")]
    gemini_model: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let gemini_model = gemini_model
        .filter(|model| !model.is_empty())
        .unwrap_or_else(|| laravel::config().section::<AiCategorization>().model.clone());
    let Some(candidates) = eval_candidates(&backend, gemini_model, console).await? else {
        return Ok(1);
    };
    let Some(groups) = eval_sample(sample, per_user, seed, user.as_deref(), console).await? else {
        return Ok(1);
    };

    let mut runs = Vec::new();
    for candidate in &candidates {
        console.info(format!("Running {}…", candidate.name()));
        let total = groups.iter().map(|group| group.transactions.len()).sum::<usize>();
        let started = std::time::Instant::now();
        let run = {
            let mut progress = console.progress(total as u64, candidate.name())?;
            let run = evaluation::run(candidate, &groups, |count| progress.advance(count as u64)).await;
            progress.finish("")?;
            run
        };
        console.line(format!("Wall time: {:.1}s", started.elapsed().as_secs_f64()));
        runs.push(run);
    }

    let expected: HashMap<Uuid, Uuid> = groups
        .iter()
        .flat_map(|group| &group.transactions)
        .filter_map(|transaction| Some((transaction.id, transaction.category_id?)))
        .collect();
    render_eval_summary(&runs, &expected, console).await?;
    render_calibration(&runs, &expected, console);
    render_head_to_head(&runs, &expected, console);
    for run in &runs {
        let mut counted: Vec<(&String, usize)> = Vec::new();
        for error in &run.errors {
            match counted.iter_mut().find(|(seen, _)| *seen == error) {
                Some((_, times)) => *times += 1,
                None => counted.push((error, 1)),
            }
        }
        for (error, times) in counted {
            console.warn(format!("{}: {times}× {error}", run.backend));
        }
    }
    let path = write_eval_csv(&runs, &groups).await?;
    console.info(format!("Per-transaction results: {path}"));

    Ok(0)
}

/// `backends()`: the backends `--backend` names (both when none), or `None` after saying why not.
async fn eval_candidates(
    names: &[String],
    gemini_model: String,
    console: &mut Console,
) -> laravel::Result<Option<Vec<evaluation::Candidate>>> {
    let names: Vec<&str> = if names.is_empty() {
        vec!["gemini", "jev"]
    } else {
        names.iter().map(String::as_str).collect()
    };
    let unknown: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| !["gemini", "jev"].contains(name))
        .collect();
    if !unknown.is_empty() {
        console.error(format!("Unknown backend: {}. Use gemini or jev.", unknown.join(", ")));
        return Ok(None);
    }
    if names.contains(&"jev") && !TypeSafe::enabled().await? {
        console.error("Jev needs TYPESAFE_API_KEY.");
        return Ok(None);
    }

    Ok(Some(
        names
            .into_iter()
            .map(|name| match name {
                "gemini" => evaluation::Candidate::Gemini {
                    model: gemini_model.clone(),
                },
                _ => evaluation::Candidate::Jev,
            })
            .collect(),
    ))
}

/// `sample()`: the sample to send, or `None` when there is none or the person running it declines.
async fn eval_sample(
    size: i64,
    per_user: i64,
    seed: Option<i64>,
    user: Option<&str>,
    console: &mut Console,
) -> laravel::Result<Option<Vec<evaluation::Group>>> {
    let user_id = match user.filter(|user| !user.is_empty()) {
        Some(identifier) => match user_by_email_or_id(identifier).await? {
            Some(user) => Some(user.id),
            None => {
                console.error("User not found.");
                return Ok(None);
            }
        },
        None => None,
    };
    let seed = seed.unwrap_or_else(random_seed);
    let groups = evaluation::sample(
        usize::try_from(size).unwrap_or(0),
        usize::try_from(per_user.max(1)).unwrap_or(1),
        seed,
        user_id,
    )
    .await?;
    let total: usize = groups.iter().map(|group| group.transactions.len()).sum();
    if total == 0 {
        console.warn("No hand-categorized transactions from users with an active AI consent.");
        return Ok(None);
    }
    console.line(format!(
        "Sample: {total} transactions from {} users (seed {seed})",
        groups.len()
    ));

    Ok(console
        .confirm("Send them to the selected providers?")
        .default(true)
        .await?
        .then_some(groups))
}

/// `renderSummary()`: one column per backend.
async fn render_eval_summary(
    runs: &[evaluation::BackendRun],
    expected: &HashMap<Uuid, Uuid>,
    console: &mut Console,
) -> laravel::Result<()> {
    let config = laravel::config().section::<AiCategorization>().clone();
    let (label_bar, rule_bar) = (config.label_confidence, config.rule_confidence);
    let mut columns: Vec<Vec<String>> = Vec::new();
    for run in runs {
        let answered = run.sent() - run.failed.len();
        let all = run.tally(expected, |_| true);
        let applied = run.tally(expected, |prediction| prediction.confidence >= label_bar);
        let rules = run.tally(expected, |prediction| {
            prediction.merchant_unambiguous && prediction.confidence >= rule_bar
        });
        let cost = run.cost().await?;
        #[allow(clippy::cast_precision_loss, reason = "a transaction count")]
        let per_thousand = match cost {
            Some(cost) if run.sent() > 0 => format!("${:.4}", cost / run.sent() as f64 * 1000.0),
            _ => "—".to_owned(),
        };
        columns.push(vec![
            run.model.clone(),
            format!("{} / {}", run.sent(), run.failed.len()),
            share(all.correct, answered),
            share(all.count, answered),
            share(all.correct, all.count),
            share(applied.count, answered),
            share(applied.correct, applied.count),
            share(rules.count, answered),
            share(rules.correct, rules.count),
            format!("{:.2}s / {:.2}s", run.latency(0.5), run.latency(0.95)),
            run.retries.to_string(),
            format!("{} / {}", tokens(run.tokens.input), tokens(run.tokens.output)),
            cost.map_or_else(
                || "unknown (no price for model)".to_owned(),
                |cost| format!("${cost:.4}"),
            ),
            per_thousand,
        ]);
    }
    let metrics = [
        "Model".to_owned(),
        "Sent / failed".to_owned(),
        "Accuracy (all answered calls)".to_owned(),
        "Coverage (gave a category)".to_owned(),
        "Precision when it gives one".to_owned(),
        format!("Auto-applied (≥ {})", money::php_float_string(label_bar)),
        "Precision of auto-applied".to_owned(),
        format!("Rule candidates (≥ {}, unambiguous)", money::php_float_string(rule_bar)),
        "Precision of rule candidates".to_owned(),
        "Latency per call p50 / p95".to_owned(),
        "Retries".to_owned(),
        "Tokens in / out".to_owned(),
        "Cost of this run".to_owned(),
        "Cost per 1,000 transactions".to_owned(),
    ];

    let mut headers = vec![String::new()];
    headers.extend(runs.iter().map(|run| run.backend.to_owned()));
    let rows = metrics
        .iter()
        .enumerate()
        .map(|(index, metric)| {
            let mut row = vec![metric.clone()];
            row.extend(columns.iter().map(|column| column[index].clone()));
            row
        })
        .collect();
    one_column_per_backend(console, headers, rows);

    Ok(())
}

/// `renderCalibration()`: precision per confidence range. A well-calibrated model is right about
/// 90 % of the time when it says 0.9, which is what makes the label bar meaningful.
fn render_calibration(runs: &[evaluation::BackendRun], expected: &HashMap<Uuid, Uuid>, console: &mut Console) {
    let mut headers = vec!["Confidence".to_owned()];
    headers.extend(runs.iter().map(|run| format!("{} (n · precision)", run.backend)));
    let rows = CALIBRATION_BUCKETS
        .iter()
        .map(|&(from, to)| {
            let mut row = vec![format!("{from:.2} – {:.2}", to.min(1.0))];
            row.extend(runs.iter().map(|run| {
                let bucket = run.tally(expected, |prediction| {
                    prediction.confidence >= from && prediction.confidence < to
                });
                format!("{} · {}", bucket.count, share(bucket.correct, bucket.count))
            }));
            row
        })
        .collect();
    one_column_per_backend(console, headers, rows);
}

/// A table with a label column and one column per backend evaluated (one or two).
fn one_column_per_backend(console: &mut Console, headers: Vec<String>, rows: Vec<Vec<String>>) {
    fn fixed<const N: usize>(cells: Vec<String>) -> [String; N] {
        cells
            .try_into()
            .unwrap_or_else(|cells: Vec<String>| panic!("{} cells for {N} columns", cells.len()))
    }

    match headers.len() {
        2 => console.table(fixed::<2>(headers), rows.into_iter().map(fixed::<2>)),
        _ => console.table(fixed::<3>(headers), rows.into_iter().map(fixed::<3>)),
    }
}

/// `renderHeadToHead()`: with two backends, which got each transaction right.
fn render_head_to_head(runs: &[evaluation::BackendRun], expected: &HashMap<Uuid, Uuid>, console: &mut Console) {
    let [first, second] = runs else {
        return;
    };
    let mut outcomes = [0_usize; 4];
    for (id, category_id) in expected {
        let (Some(first_answer), Some(second_answer)) = (first.predictions.get(id), second.predictions.get(id)) else {
            continue;
        };
        let first_right = first_answer.category_id == Some(*category_id);
        let second_right = second_answer.category_id == Some(*category_id);
        outcomes[match (first_right, second_right) {
            (true, true) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (false, false) => 3,
        }] += 1;
    }
    let labels = [
        "Both right".to_owned(),
        format!("Only {} right", first.backend),
        format!("Only {} right", second.backend),
        "Both wrong or empty".to_owned(),
    ];
    console.table(
        ["Head to head", "Transactions"],
        labels
            .into_iter()
            .zip(outcomes)
            .map(|(label, count)| [label, count.to_string()]),
    );
}

/// `writeCsv()`: one row per transaction with every backend's answer side by side, for reading the
/// misses. It holds user data, so it stays on the local disk.
async fn write_eval_csv(runs: &[evaluation::BackendRun], groups: &[evaluation::Group]) -> laravel::Result<String> {
    let mut header: Vec<String> = [
        "user_id",
        "transaction_id",
        "description",
        "amount",
        "currency",
        "expected",
    ]
    .map(str::to_owned)
    .to_vec();
    for run in runs {
        for column in ["category", "confidence", "unambiguous", "correct"] {
            header.push(format!("{}_{column}", run.backend));
        }
    }
    let mut csv = php_csv_line(&header);
    for group in groups {
        for transaction in &group.transactions {
            let expected = transaction.category_id;
            let path_of = |category_id: Option<Uuid>| {
                category_id
                    .and_then(|id| group.catalog.path_for_category_id(id))
                    .unwrap_or_default()
                    .to_owned()
            };
            let mut row = vec![
                group.user_id.to_string(),
                transaction.id.to_string(),
                transaction.description.clone(),
                transaction.amount.to_string(),
                transaction.currency_code.clone(),
                path_of(expected),
            ];
            for run in runs {
                match run.predictions.get(&transaction.id) {
                    None => row.extend(["FAILED", "", "", ""].map(str::to_owned)),
                    Some(prediction) => row.extend([
                        path_of(prediction.category_id),
                        format!("{:.3}", prediction.confidence),
                        if prediction.merchant_unambiguous { "yes" } else { "no" }.to_owned(),
                        if prediction.category_id == expected {
                            "yes"
                        } else {
                            "no"
                        }
                        .to_owned(),
                    ]),
                }
            }
            csv.push_str(&php_csv_line(&row));
        }
    }

    let file = format!("ai-eval/{}.csv", laravel::now().strftime("%Y%m%d-%H%M%S"));
    let disk = storage::disk("local")?;
    disk.put(&file, csv).await?;

    Ok(disk.path(&file)?.map_or(file, |path| path.display().to_string()))
}

/// A row as PHP's `fputcsv()` writes it: a field holding a delimiter, quote, space, tab, line break
/// or backslash is quoted, its quotes doubled.
fn php_csv_line(fields: &[String]) -> String {
    let quoted: Vec<String> = fields
        .iter()
        .map(|field| {
            if field.contains([',', '"', ' ', '\t', '\r', '\n', '\\']) {
                format!("\"{}\"", field.replace('"', "\"\""))
            } else {
                field.clone()
            }
        })
        .collect();

    format!("{}\n", quoted.join(","))
}

/// `random_int(1, PHP_INT_MAX)`.
fn random_seed() -> i64 {
    let bytes = laravel::str::uuid().into_bytes();
    let mut first = [0; 8];
    first.copy_from_slice(&bytes[..8]);

    (i64::from_le_bytes(first) & i64::MAX).max(1)
}

/// `rate()`: `12.5% (1/8)`, or `—` out of nothing.
fn share(part: usize, whole: usize) -> String {
    if whole == 0 {
        return "—".to_owned();
    }
    #[allow(clippy::cast_precision_loss, reason = "transaction counts")]
    let percent = part as f64 / whole as f64 * 100.0;

    format!("{percent:.1}% ({part}/{whole})")
}

/// `number_format()` of a token count: `1,000,000`.
fn tokens(count: i64) -> String {
    #[allow(clippy::cast_precision_loss, reason = "a token count, far below 2^53")]
    let count = count as f64;

    money::number_format(count, 0)
}
