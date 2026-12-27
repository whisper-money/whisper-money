use serde::{Deserialize, Serialize};

/// Where a failed payment is in its sequence of emails: `App\Enums\DunningStep`.
// @parity enum:App\Enums\DunningStep
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum DunningStep {
    #[serde(rename = "first")]
    First,
    #[serde(rename = "day_3")]
    Reminder,
    #[serde(rename = "day_7")]
    SecondReminder,
    #[serde(rename = "final")]
    FinalNotice,
}

impl DunningStep {
    /// The reminders, latest first.
    const REMINDERS: [Self; 3] = [Self::FinalNotice, Self::SecondReminder, Self::Reminder];

    /// The backing value, such as `day_3`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Reminder => "day_3",
            Self::SecondReminder => "day_7",
            Self::FinalNotice => "final",
        }
    }

    #[must_use]
    pub const fn days_after_failure(self) -> i32 {
        match self {
            Self::First => 0,
            Self::Reminder => 3,
            Self::SecondReminder => 7,
            Self::FinalNotice => 14,
        }
    }

    #[must_use]
    pub fn is_reminder(self) -> bool {
        self != Self::First
    }

    /// The latest reminder due so many days after the first failure, or none before the first one.
    /// Only the latest: a run that was missed doesn't make the reader catch up on two emails at once.
    #[must_use]
    pub fn reminder_due_after(days: i32) -> Option<Self> {
        Self::REMINDERS
            .into_iter()
            .find(|step| step.days_after_failure() <= days)
    }
}
