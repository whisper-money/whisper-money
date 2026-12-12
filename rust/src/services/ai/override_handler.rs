//! `App\Services\Ai\CategoryOverrideHandler`: what happens when a user replaces a transaction's
//! category the system gave it (the AI directly, an ai rule, or a rule learned from an earlier
//! correction). The choice is learned as a rule, so the same mistake isn't made again; a correction
//! of the AI is also logged for calibration, and the ai rules carrying the merchant let go of it.
//! A user's own rules, bank categories and manual categories are never learned from.

use laravel::model::create;
use laravel::str::Uuid;

use crate::enums::{CategorySource, RuleOrigin};
use crate::models::concerns::SoftDeletes;
use crate::models::{AutomationRule, CategoryCorrection, Transaction};
use crate::services::ai::rule_learner::RuleLearner;

/// One handler serves one request, its learner keeping each user's description corpus throughout a
/// bulk correction.
#[derive(Default)]
pub struct CategoryOverrideHandler {
    learner: RuleLearner,
}

impl CategoryOverrideHandler {
    /// Learns from the user moving `transaction` to `new_category_id`, to be called while it still
    /// holds its previous categorization: `record()`. Returns the rule now carrying the correction,
    /// or `None` when nothing was learned. Learning never fails the correction: an error is reported
    /// and nothing is returned.
    ///
    /// # Errors
    ///
    /// Fails when the rule that categorized the transaction can't be read.
    pub async fn record(
        &mut self,
        transaction: &Transaction,
        new_category_id: Option<Uuid>,
    ) -> laravel::Result<Option<AutomationRule>> {
        if new_category_id == transaction.category_id {
            return Ok(None);
        }

        let rule_origin = match transaction.categorized_by_rule_id {
            Some(rule_id) => {
                AutomationRule::query()
                    .filter(AutomationRule::id.eq(rule_id) & AutomationRule::not_deleted())
                    .value(AutomationRule::origin)
                    .await?
            }
            None => None,
        };
        let ai_driven = transaction.category_source == Some(CategorySource::Ai) || rule_origin == Some(RuleOrigin::Ai);
        if !ai_driven && rule_origin != Some(RuleOrigin::Correction) {
            return Ok(None);
        }

        match self.learn(transaction, new_category_id, ai_driven).await {
            Ok(rule) => Ok(rule),
            Err(error) => {
                laravel::report(error);
                Ok(None)
            }
        }
    }

    async fn learn(
        &mut self,
        transaction: &Transaction,
        new_category_id: Option<Uuid>,
        ai_driven: bool,
    ) -> laravel::Result<Option<AutomationRule>> {
        // Only an AI assignment calibrates the AI: a correction rule overruled isn't an AI miss.
        if ai_driven {
            create!(CategoryCorrection {
                user_id: transaction.user_id,
                transaction_id: transaction.id,
                from_category_id: transaction.category_id,
                to_category_id: new_category_id,
                source: transaction.category_source.unwrap_or(CategorySource::Rule),
                confidence: transaction.ai_confidence.clone(),
            })
            .await?;
        }

        self.learner.forget_from_ai_rules(transaction).await?;

        self.learner.learn_from_correction(transaction, new_category_id).await
    }
}
