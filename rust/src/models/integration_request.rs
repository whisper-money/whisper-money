use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, create, factory, model, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::IntegrationRequestStatus;
use crate::models::concerns::SoftDeletes;
use crate::models::{User, model_date};
use crate::support::strings;

/// A row of `integration_requests`: a bank or service a user asked the app to support, which others
/// vote for and an admin reviews.
#[model]
pub struct IntegrationRequest {
    pub id: Uuid,
    #[serde(skip)]
    pub user_id: Uuid,
    pub name: String,
    pub url: String,
    #[default]
    pub status: IntegrationRequestStatus,
    pub comment: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(skip)]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
    #[has_many]
    pub votes: HasMany<IntegrationRequestVote>,
}

impl IntegrationRequest {
    /// Sets the admin's verdict, keeping `comment` only for a status that keeps one and only when
    /// it says something.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be updated.
    pub async fn review(&mut self, status: IntegrationRequestStatus, comment: Option<&str>) -> laravel::Result<()> {
        let comment = comment
            .filter(|comment| status.keeps_comment() && !strings::trim(comment).is_empty())
            .map(str::to_owned);

        update!(self {
            status: status,
            comment: comment
        })
        .await?;

        Ok(())
    }
}

/// A row of `integration_request_votes`: a user backing a request, once.
#[model]
pub struct IntegrationRequestVote {
    pub id: Uuid,
    pub integration_request_id: Uuid,
    pub user_id: Uuid,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub integration_request: BelongsTo<IntegrationRequest>,
    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
}

/// `Database\Factories\IntegrationRequestFactory`: a pending request.
#[factory(IntegrationRequest)]
pub struct IntegrationRequestFactory;

impl IntegrationRequestFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<IntegrationRequest> {
        create!(IntegrationRequest {
            name: fake.company(),
            url: fake.url(),
            status: IntegrationRequestStatus::Pending,
            user: User::factory(),
        })
    }

    /// A request in `status`: `approved()`, `inProgress()`, `rejected()`, `done()`. `notDoable()`
    /// is [`IntegrationRequestFactory::not_doable`], which also says why.
    #[must_use]
    pub fn with_status(self, status: IntegrationRequestStatus) -> Self {
        self.state(move |request, _| request.status(status))
    }

    #[must_use]
    pub fn not_doable(self) -> Self {
        self.state(|request, fake| {
            request
                .status(IntegrationRequestStatus::NotDoable)
                .comment(fake.sentence())
        })
    }
}

/// `Database\Factories\IntegrationRequestVoteFactory`.
#[factory(IntegrationRequestVote)]
pub struct IntegrationRequestVoteFactory;

impl IntegrationRequestVoteFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<IntegrationRequestVote> {
        create!(IntegrationRequestVote {
            integration_request: IntegrationRequest::factory(),
            user: User::factory(),
        })
    }
}
