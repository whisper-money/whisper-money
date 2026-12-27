use laravel::prelude::*;
use serde::{Deserialize, Serialize};

/// Where a newsletter is on its one-way trip: written, waiting for its time, being fanned out to
/// its recipients, and out of the door. Only a draft can be edited, scheduled or sent; a scheduled
/// one can only be taken back to draft; from `sending` on it is read-only.
// @parity enum:App\Enums\NewsletterStatus
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum NewsletterStatus {
    Draft,
    Scheduled,
    Sending,
    Sent,
}

impl NewsletterStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Scheduled => "scheduled",
            Self::Sending => "sending",
            Self::Sent => "sent",
        }
    }

    #[must_use]
    pub const fn is_editable(self) -> bool {
        matches!(self, Self::Draft)
    }
}

/// What happened to one reader's copy: `queued` until its job runs, `sending` while the job holds
/// it (a row left there means the worker died mid-send, so it is not sent again), `sent` once the
/// mailer took it, `skipped` when the reader opted out or became unreachable after the fan-out,
/// `failed` when the job ran out of retries.
// @parity enum:App\Enums\NewsletterRecipientStatus
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum NewsletterRecipientStatus {
    Queued,
    Sending,
    Sent,
    Skipped,
    Failed,
}

impl NewsletterRecipientStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }
}
