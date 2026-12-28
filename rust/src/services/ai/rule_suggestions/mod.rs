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

use laravel::db::{self, Builder};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::Uuid;

use self::guard::{Suggestion, Target};
use crate::enums::SuggestionRunStatus;
use crate::models::{RuleSuggestion, SuggestionRun};
use crate::support::strings;

/// `GenerateRuleSuggestions::run()`: takes a pending run to its end. Only a run with at least one
/// usable suggestion is `completed` (and counts against the throttle); an empty or failed one may
/// be run again. A failure is reported and kept on the run.
///
/// Every transition is a conditional UPDATE on the status it leaves, so a job delivered twice can
/// neither restart a finished run nor store its suggestions again.
///
/// # Errors
///
/// Fails when the run can't be read or its status written.
pub async fn run(run: SuggestionRun) -> laravel::Result<SuggestionRun> {
    leaving(&run, [SuggestionRunStatus::Pending])
        .update()
        .status(SuggestionRunStatus::Processing)
        .await?;
    // Read back instead of trusting the count: a retry finds the run its first attempt left
    // `processing`, which it must finish.
    let Some(run) = run.fresh().await? else {
        return Ok(run);
    };
    if run.status.is_finished() {
        return Ok(run);
    }

    if let Err(error) = generate(&run).await {
        let failed = fail_unfinished(&run, &error).await;
        laravel::report(error);
        failed?;
    }

    Ok(run.fresh().await?.unwrap_or(run))
}

/// The run while it is still in one of `statuses`: what a transition updates.
fn leaving(run: &SuggestionRun, statuses: impl IntoIterator<Item = SuggestionRunStatus>) -> Builder<SuggestionRun> {
    SuggestionRun::query().filter(SuggestionRun::id.eq(run.id) & SuggestionRun::status.is_in(statuses))
}

/// `GenerateRuleSuggestionsJob::failed()`: a timeout or a crashed worker escapes the pipeline's own
/// handling, so a run not yet finished is failed here too, or it would stay `processing` and the
/// onboarding screen spin forever.
///
/// # Errors
///
/// Fails when the run can't be written.
pub async fn fail_unfinished(run: &SuggestionRun, error: &laravel::Error) -> laravel::Result<()> {
    leaving(run, [SuggestionRunStatus::Pending, SuggestionRunStatus::Processing])
        .update()
        .status(SuggestionRunStatus::Failed)
        .error(Some(strings::limit(&error.to_string(), 500, "...")))
        .await?;

    Ok(())
}

async fn generate(run: &SuggestionRun) -> laravel::Result<()> {
    let groups = aggregator::groups_for(run.user_id).await?;
    // Saved before the model is called: the generating screen polls the run and counts the
    // merchants out loud while the slow half is in flight.
    let considered: i64 = groups.iter().filter_map(|group| group["count"].as_i64()).sum();
    leaving(run, [SuggestionRunStatus::Processing])
        .update()
        .transactions_considered(u32::try_from(considered)?)
        .merchants_considered(u32::try_from(groups.len())?)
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

    let suggestions_count = u32::try_from(validated.len())?;
    db::transaction(async |_| {
        let completed = leaving(run, [SuggestionRunStatus::Processing])
            .update()
            .status(SuggestionRunStatus::Completed)
            .suggestions_count(suggestions_count)
            .await?;
        // Another delivery of the job finished the run first, and the first to finish wins.
        if completed == 0 {
            return Ok(());
        }
        for suggestion in &validated {
            store(run.id, suggestion).await?;
        }

        Ok(())
    })
    .await
}

async fn finish_empty(run: &SuggestionRun) -> laravel::Result<()> {
    leaving(run, [SuggestionRunStatus::Processing])
        .update()
        .status(SuggestionRunStatus::Empty)
        .suggestions_count(0_u32)
        .await?;

    Ok(())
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
