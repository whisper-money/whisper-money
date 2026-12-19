//! `App\Http\Controllers\IntegrationRequestController`: the community board where users propose
//! the banks and services the app should connect to and vote for them, a few actions a month.

use laravel::db;
use laravel::http::StatusCode;
use laravel::inertia::Page;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::validation::{Rule, Rules, ValidRequest, ValidatesRequest};
use serde::Serialize;
use serde_json::{Value, json};

use super::{dashboard, translate};
use crate::config::accounts::Accounts;
use crate::enums::IntegrationRequestStatus;
use crate::models::{IntegrationRequest, IntegrationRequestVote, User, php_date};
use crate::rules::{TooLarge, url_pattern};
use crate::support::dates;

const FREE_MONTHLY_ACTION_LIMIT: i64 = 3;

const PRO_MONTHLY_ACTION_LIMIT: i64 = 9;

const MAX_URL_LENGTH: usize = 2048;

/// `StoreIntegrationRequestRequest`. The fields are read untyped so every field's rules run at once,
/// as PHP's do: a value that isn't text fails `name`'s `string` and `url`'s `url` rule rather than
/// stopping the whole form.
// @parity form-request:App\Http\Requests\StoreIntegrationRequestRequest
#[laravel::input]
pub struct StoreIntegrationRequest {
    name: Option<Value>,
    url: Option<Value>,
}

impl ValidatesRequest for StoreIntegrationRequest {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    /// Every field's rules in one pass, so a request missing its name still hears about its address,
    /// with `url`'s in PHP's order (`required`, `url`, `max:2048`): a long address that is not one
    /// reports the format first.
    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let mut url = vec![
            Rule::required(),
            Rule::from(url_pattern().clone()).message("The :attribute field must be a valid URL."),
        ];
        url.extend(TooLarge::check(self.url.as_ref(), MAX_URL_LENGTH));

        Ok(rules
            .field("name", [Rule::required(), Rule::string(), Rule::max_length(255)])
            .field("url", url))
    }
}

/// A request as the board lists it: the model, its vote count and whether the reader voted for it
/// at all and this month.
#[derive(Debug, Serialize, db::FromRow)]
struct Listed {
    id: Uuid,
    name: String,
    url: String,
    status: IntegrationRequestStatus,
    comment: Option<String>,
    #[serde(serialize_with = "php_date::serialize")]
    created_at: Option<Timestamp>,
    votes_count: i64,
    has_voted: bool,
    can_unvote: bool,
}

/// The dashboard with the board's drawer open on top of it.
///
/// Partial as the dashboard is (A10b).
// @parity route:GET /integration-requests partial
pub async fn index(user: Authenticated<User>, selection: Query<dashboard::show::Selection>) -> laravel::Result<Page> {
    Ok(dashboard::show(user, selection)
        .await?
        .with("openIntegrationRequests", true))
}

// @parity route:GET /integration-requests/data
pub async fn data(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    board(&user, &Quota::of(&user).await?, StatusCode::OK).await
}

/// A new request, voted for by its author: two actions. The admin's skip moderation.
// @parity route:POST /integration-requests
pub async fn store(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<StoreIntegrationRequest>,
) -> laravel::Result<Response> {
    let (form, _) = input.into_parts();

    let quota = Quota::of(&user).await?;
    if quota.remaining(&user).await? < 2 {
        return Ok(quota.reached());
    }

    let status = if quota.admin {
        IntegrationRequestStatus::Approved
    } else {
        IntegrationRequestStatus::Pending
    };
    let request = create!(IntegrationRequest {
        name: text(form.name),
        url: text(form.url),
        status: status,
        user_id: user.id,
    })
    .await?;
    cast_vote(&request, &user).await?;

    board(&user, &quota, StatusCode::CREATED).await
}

/// One more vote: votes are not toggles, a user may back a request as many times as they have
/// actions left. Only a public request, or a pending one of the reader's own, takes votes.
// @parity route:POST /integration-requests/{integrationRequest}/vote
pub async fn vote(Authenticated(user): Authenticated<User>, request: IntegrationRequest) -> laravel::Result<Response> {
    let open = matches!(
        request.status,
        IntegrationRequestStatus::Approved | IntegrationRequestStatus::InProgress
    ) || (request.status == IntegrationRequestStatus::Pending && request.user_id == user.id);
    if !open {
        laravel::abort!(404);
    }

    let quota = Quota::of(&user).await?;
    if quota.remaining(&user).await? <= 0 {
        return Ok(quota.reached());
    }

    cast_vote(&request, &user).await?;

    board(&user, &quota, StatusCode::OK).await
}

/// Takes back the reader's latest vote of this month, refunding its action; earlier months' stay.
/// A closed request's tally is frozen.
// @parity route:DELETE /integration-requests/{integrationRequest}/vote
pub async fn destroy_vote(
    Authenticated(user): Authenticated<User>,
    request: IntegrationRequest,
) -> laravel::Result<Response> {
    if matches!(
        request.status,
        IntegrationRequestStatus::NotDoable | IntegrationRequestStatus::Done
    ) {
        laravel::abort!(404);
    }

    let vote = IntegrationRequestVote::query()
        .filter(
            IntegrationRequestVote::integration_request_id.eq(request.id)
                & IntegrationRequestVote::user_id.eq(user.id)
                & IntegrationRequestVote::created_at.ge(month_start()),
        )
        .order_by(IntegrationRequestVote::created_at.desc())
        .first()
        .await?;
    if let Some(vote) = vote {
        vote.delete().await?;
    }

    board(&user, &Quota::of(&user).await?, StatusCode::OK).await
}

/// A field the rules already checked is text.
fn text(value: Option<Value>) -> String {
    value
        .as_ref()
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_default()
}

async fn cast_vote(request: &IntegrationRequest, user: &User) -> laravel::Result<()> {
    create!(IntegrationRequestVote {
        integration_request_id: request.id,
        user_id: user.id,
    })
    .await?;

    Ok(())
}

/// `payload()`: the board and the reader's quota, which the page, the drawer and every change
/// share.
async fn board(user: &User, quota: &Quota, status: StatusCode) -> laravel::Result<Response> {
    let body = json!({
        "requests": listed(user).await?,
        "actionsRemaining": quota.remaining(user).await?,
    });

    Ok((status, Json(body)).into_response())
}

/// `list()`: the public requests and the reader's own pending ones, the closed ones last, then
/// most voted and newest first. Rejected ones are never listed.
async fn listed(user: &User) -> laravel::Result<Vec<Listed>> {
    let user_id = user.id;
    let month_start = month_start();
    let (pending, approved, in_progress, not_doable, done) = (
        IntegrationRequestStatus::Pending,
        IntegrationRequestStatus::Approved,
        IntegrationRequestStatus::InProgress,
        IntegrationRequestStatus::NotDoable,
        IntegrationRequestStatus::Done,
    );

    db::query!(
        "SELECT integration_requests.id, integration_requests.name, integration_requests.url,
                integration_requests.status, integration_requests.comment, integration_requests.created_at,
                (SELECT COUNT(*) FROM integration_request_votes
                  WHERE integration_request_votes.integration_request_id = integration_requests.id) AS votes_count,
                EXISTS(SELECT 1 FROM integration_request_votes
                  WHERE integration_request_votes.integration_request_id = integration_requests.id
                    AND integration_request_votes.user_id = {user_id}) AS has_voted,
                EXISTS(SELECT 1 FROM integration_request_votes
                  WHERE integration_request_votes.integration_request_id = integration_requests.id
                    AND integration_request_votes.user_id = {user_id}
                    AND integration_request_votes.created_at >= {month_start}) AS can_unvote
           FROM integration_requests
          WHERE integration_requests.status IN ({approved}, {in_progress}, {not_doable}, {done})
             OR (integration_requests.status = {pending} AND integration_requests.user_id = {user_id})
          ORDER BY CASE WHEN integration_requests.status IN ({not_doable}, {done}) THEN 1 ELSE 0 END,
                   votes_count DESC, integration_requests.created_at DESC"
    )
    .select_as()
    .await
}

/// The reader's monthly allowance of actions (a request or a vote each): their plan's, uncapped for
/// the admin.
struct Quota {
    limit: i64,
    admin: bool,
}

impl Quota {
    async fn of(user: &User) -> laravel::Result<Self> {
        let limit = if user.has_pro_plan().await? {
            PRO_MONTHLY_ACTION_LIMIT
        } else {
            FREE_MONTHLY_ACTION_LIMIT
        };

        Ok(Self {
            limit,
            admin: user.is_admin(&Accounts::current().await?),
        })
    }

    /// What is left of the month's allowance. The admin always has it whole, so neither these
    /// checks nor the board's buttons ever stop them.
    async fn remaining(&self, user: &User) -> laravel::Result<i64> {
        if self.admin {
            return Ok(self.limit);
        }

        let start = month_start();
        let requests = IntegrationRequest::query()
            .filter(IntegrationRequest::user_id.eq(user.id) & IntegrationRequest::created_at.ge(start))
            .count()
            .await?;
        let votes = IntegrationRequestVote::query()
            .filter(IntegrationRequestVote::user_id.eq(user.id) & IntegrationRequestVote::created_at.ge(start))
            .count()
            .await?;
        let used = i64::try_from(requests + votes).unwrap_or(i64::MAX);

        Ok((self.limit - used).max(0))
    }

    fn reached(&self) -> Response {
        let message =
            translate("You have reached your monthly limit of :count integration actions. Try again next month.")
                .replace(":count", &self.limit.to_string());

        (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "message": message }))).into_response()
    }
}

/// `now()->startOfMonth()`, in the app's time zone, UTC.
fn month_start() -> Timestamp {
    dates::utc(laravel::now().date().first_of_month().at(0, 0, 0, 0))
}
