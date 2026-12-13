//! The AI's rule suggestions: `GenerateRuleSuggestions`, which folds a user's uncategorized
//! transactions into groups ([`aggregator`]), asks the model for a rule per group ([`generator`]),
//! keeps the safe ones ([`guard`]) without the redundant ones ([`consolidator`]) and stores them on
//! the run; [`availability`] says who may ask for a run and when.

pub mod aggregator;
pub mod apply;
pub mod availability;
pub mod consolidator;
pub mod generator;
pub mod guard;

use std::str::FromStr;

use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::str::Uuid;

use self::guard::{Suggestion, Target};
use crate::enums::SuggestionRunStatus;
use crate::models::{RuleSuggestion, SuggestionRun};
use crate::support::php_str;

/// `GenerateRuleSuggestions::run()`: takes a pending run to its end. Only a run with at least one
/// usable suggestion is `completed` (and counts against the throttle); an empty or failed one may
/// be run again. A failure is reported and kept on the run.
///
/// # Errors
///
/// Fails when the run's status can't be written.
pub async fn run(mut run: SuggestionRun) -> laravel::Result<SuggestionRun> {
    update!(run {
        status: SuggestionRunStatus::Processing
    })
    .await?;

    if let Err(error) = generate(&mut run).await {
        let message = php_str::limit(&error.to_string(), 500, "...");
        laravel::report(error);
        update!(run {
            status: SuggestionRunStatus::Failed,
            error: Some(message),
        })
        .await?;
    }

    Ok(run)
}

/// `GenerateRuleSuggestionsJob::failed()`: a timeout or a crashed worker escapes the pipeline's own
/// handling, so a run not yet finished is failed here too, or it would stay `processing` and the
/// onboarding screen spin forever.
///
/// # Errors
///
/// Fails when the run can't be read or written.
pub async fn fail_unfinished(run: &SuggestionRun, error: &laravel::Error) -> laravel::Result<()> {
    let Some(mut run) = run.fresh().await? else {
        return Ok(());
    };
    if run.status.is_finished() {
        return Ok(());
    }

    update!(run {
        status: SuggestionRunStatus::Failed,
        error: Some(php_str::limit(&error.to_string(), 500, "...")),
    })
    .await
}

async fn generate(run: &mut SuggestionRun) -> laravel::Result<()> {
    let groups = aggregator::groups_for(run.user_id).await?;
    // Saved before the model is called: the generating screen polls the run and counts the
    // merchants out loud while the slow half is in flight.
    let considered: i64 = groups.iter().filter_map(|group| group["count"].as_i64()).sum();
    update!(run {
        transactions_considered: u32::try_from(considered)?,
        merchants_considered: u32::try_from(groups.len())?,
    })
    .await?;
    if groups.is_empty() {
        return finish_empty(run).await;
    }

    let categories = aggregator::category_options(run.user_id).await?;
    let raw = generator::generate(&groups, &categories).await?;
    let validated = consolidator::consolidate(guard::validate(run.user_id, &raw, &categories).await?);
    if validated.is_empty() {
        return finish_empty(run).await;
    }

    for suggestion in &validated {
        store(run.id, suggestion).await?;
    }
    update!(run {
        status: SuggestionRunStatus::Completed,
        suggestions_count: u32::try_from(validated.len())?,
    })
    .await
}

async fn finish_empty(run: &mut SuggestionRun) -> laravel::Result<()> {
    update!(run {
        status: SuggestionRunStatus::Empty,
        suggestions_count: 0_u32,
    })
    .await
}

async fn store(run_id: Uuid, suggestion: &Suggestion) -> laravel::Result<()> {
    let (proposed_category_id, new_category_name, new_category_direction) = match &suggestion.target {
        Target::Existing(category_id) => (Some(*category_id), None, None),
        Target::New { name, direction } => (None, Some(name.clone()), Some(direction.clone())),
    };

    create!(RuleSuggestion {
        suggestion_run_id: run_id,
        group_key: suggestion.group_key.clone(),
        match_field: suggestion.field.column(),
        match_operator: suggestion.operator.name(),
        match_token: suggestion.token.clone(),
        proposed_category_id: proposed_category_id,
        new_category_name: new_category_name,
        new_category_parent_id: None,
        new_category_direction: new_category_direction,
        confidence: Decimal::from_str(&suggestion.confidence.to_string())
            .map_err(|error| laravel::Error::msg(error.to_string()))?,
        group_size: u32::try_from(suggestion.group_size)?,
        sample_descriptions: Some(serde_json::to_value(&suggestion.sample_descriptions)?),
    })
    .await?;

    Ok(())
}
