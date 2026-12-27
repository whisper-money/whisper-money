//! `App\Services\Forecast\ForecastSpikeAnswers`: "was it a one-off or does it repeat?".

use std::collections::HashMap;

use laravel::model::create;

use crate::enums::{ForecastConfidence, ForecastExclusionReason, ForecastFrequency, ForecastSpikeAnswer};
use crate::models::{ForecastExcludedTransaction, Transaction};
use crate::services::forecast::suggestions::{self, ForecastCandidate, build};

/// Records the answer about a charge. A one-off leaves it out of the estimate, once; a charge that
/// repeats goes back into it and gives the yearly line it would become, creating nothing
/// (`answer()`).
///
/// # Errors
///
/// Fails when the rows can't be read or written.
pub async fn answer(
    transaction: &mut Transaction,
    answer: ForecastSpikeAnswer,
) -> laravel::Result<Option<ForecastCandidate>> {
    if answer == ForecastSpikeAnswer::OneOff {
        ForecastExcludedTransaction::first_or_create(
            ForecastExcludedTransaction::transaction_id.eq(transaction.id),
            create!(ForecastExcludedTransaction {
                reason: ForecastExclusionReason::OneOff,
                ..
            }),
        )
        .await?;

        return Ok(None);
    }

    ForecastExcludedTransaction::query()
        .filter(ForecastExcludedTransaction::transaction_id.eq(transaction.id))
        .delete()
        .await?;
    transaction.load(Transaction::account).await?;
    let fingerprint = suggestions::fingerprint(Some(transaction.source_text()), transaction.creditor_name.as_deref());

    Ok(Some(build(
        &[&*transaction],
        ForecastFrequency::Yearly,
        ForecastConfidence::Review,
        (!fingerprint.is_empty()).then_some(fingerprint),
        &HashMap::new(),
    )))
}
