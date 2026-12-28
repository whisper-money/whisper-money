use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::{Dates, Timestamp, ToSpan};

use crate::models::{Space, User, model_date};

/// A row of `space_invitations`: an email invited into a space, until it accepts or expires.
#[model]
pub struct SpaceInvitation {
    pub id: Uuid,
    pub space_id: Uuid,
    pub invited_by_id: Option<Uuid>,
    pub email: String,
    #[default]
    pub role: String,
    pub token: String,
    #[serde(serialize_with = "model_date::serialize")]
    pub expires_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub accepted_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub space: BelongsTo<Space>,
    #[belongs_to(foreign_key = "invited_by_id")]
    pub invited_by: BelongsTo<Option<User>>,
}

impl SpaceInvitation {
    /// Whether the invitation has an expiry that has passed. One without an expiry never expires.
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.expires_at.is_some_and(|expires_at| expires_at.is_past())
    }

    #[must_use]
    pub const fn is_accepted(&self) -> bool {
        self.accepted_at.is_some()
    }
}

/// A pending invitation into a new shared space, valid for a week. The PHP app has no factory for
/// invitations; this one is for the Rust tests of the spaces tasks.
#[factory(SpaceInvitation)]
pub struct SpaceInvitationFactory;

impl SpaceInvitationFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<SpaceInvitation> {
        create!(SpaceInvitation {
            space: Space::factory(),
            email: fake.unique().email(),
            role: "member",
            token: fake.unique().alphanumeric(64),
            expires_at: laravel::now().plus(7.days()).timestamp(),
        })
    }

    #[must_use]
    pub fn expired(self) -> Self {
        self.state(|invitation, _| invitation.expires_at(laravel::now().minus(1.days()).timestamp()))
    }

    #[must_use]
    pub fn accepted(self) -> Self {
        self.state(|invitation, _| invitation.accepted_at(laravel::now().timestamp()))
    }
}
