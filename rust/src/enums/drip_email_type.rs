use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Which email a `user_mail_logs` row records, stored in `user_mail_logs.email_type`.
// @parity enum:App\Enums\DripEmailType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum DripEmailType {
    BankTransactionsSynced,
    Welcome,
    OnboardingReminder,
    PromoCode,
    ImportHelp,
    Feedback,
    SubscriptionCancelled,
    PaywallFollowUp,
    AiConsentFollowUp,
    Update,
    BankOutage,
    BankConnectFailed,
    BankNotice,
    ConnectionExpiring,
    InactiveNoBank,
    InactiveBanked,
    TrialEnding,
    TrialEndingCanceled,
    AnnualRenewal,
    SubscriptionResuming,
    MonthlySummary,
    MonthlySummaryReminder,
    AchievementsUnlocked,
    PaymentFailed,
    PaymentActionRequired,
    BankReconnect,
}

impl DripEmailType {
    /// Every case, in the PHP enum's order.
    pub const ALL: [Self; 26] = [
        Self::BankTransactionsSynced,
        Self::Welcome,
        Self::OnboardingReminder,
        Self::PromoCode,
        Self::ImportHelp,
        Self::Feedback,
        Self::SubscriptionCancelled,
        Self::PaywallFollowUp,
        Self::AiConsentFollowUp,
        Self::Update,
        Self::BankOutage,
        Self::BankConnectFailed,
        Self::BankNotice,
        Self::ConnectionExpiring,
        Self::InactiveNoBank,
        Self::InactiveBanked,
        Self::TrialEnding,
        Self::TrialEndingCanceled,
        Self::AnnualRenewal,
        Self::SubscriptionResuming,
        Self::MonthlySummary,
        Self::MonthlySummaryReminder,
        Self::AchievementsUnlocked,
        Self::PaymentFailed,
        Self::PaymentActionRequired,
        Self::BankReconnect,
    ];

    /// The emails that sell the app rather than run it: the ones "Product news and offers"
    /// switches off. Operational mail (banks, billing, verification, the monthly summary and the
    /// achievements email) always goes out.
    pub const MARKETING: [Self; 10] = [
        Self::Welcome,
        Self::OnboardingReminder,
        Self::ImportHelp,
        Self::Feedback,
        Self::PromoCode,
        Self::PaywallFollowUp,
        Self::SubscriptionCancelled,
        Self::AiConsentFollowUp,
        Self::Update,
        Self::InactiveBanked,
    ];

    /// The emails whose only job is to nudge the user back into the app, which share a cooldown.
    pub const NUDGES: [Self; 7] = [
        Self::OnboardingReminder,
        Self::ImportHelp,
        Self::PaywallFollowUp,
        Self::AiConsentFollowUp,
        Self::InactiveNoBank,
        Self::InactiveBanked,
        Self::MonthlySummaryReminder,
    ];

    /// The backing value, such as `welcome`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BankTransactionsSynced => "bank_transactions_synced",
            Self::Welcome => "welcome",
            Self::OnboardingReminder => "onboarding_reminder",
            Self::PromoCode => "promo_code",
            Self::ImportHelp => "import_help",
            Self::Feedback => "feedback",
            Self::SubscriptionCancelled => "subscription_cancelled",
            Self::PaywallFollowUp => "paywall_follow_up",
            Self::AiConsentFollowUp => "ai_consent_follow_up",
            Self::Update => "update",
            Self::BankOutage => "bank_outage",
            Self::BankConnectFailed => "bank_connect_failed",
            Self::BankNotice => "bank_notice",
            Self::ConnectionExpiring => "connection_expiring",
            Self::InactiveNoBank => "inactive_no_bank",
            Self::InactiveBanked => "inactive_banked",
            Self::TrialEnding => "trial_ending",
            Self::TrialEndingCanceled => "trial_ending_canceled",
            Self::AnnualRenewal => "annual_renewal",
            Self::SubscriptionResuming => "subscription_resuming",
            Self::MonthlySummary => "monthly_summary",
            Self::MonthlySummaryReminder => "monthly_summary_reminder",
            Self::AchievementsUnlocked => "achievements_unlocked",
            Self::PaymentFailed => "payment_failed",
            Self::PaymentActionRequired => "payment_action_required",
            Self::BankReconnect => "bank_reconnect",
        }
    }

    #[must_use]
    pub fn is_marketing(self) -> bool {
        Self::MARKETING.contains(&self)
    }
}
