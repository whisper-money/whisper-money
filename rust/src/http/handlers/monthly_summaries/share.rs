//! A summary's public link.

use laravel::prelude::*;

use super::owned_by;
use crate::http::redirects::back;
use crate::models::{MonthlySummary, User};

/// Mints the public link: until the owner asks, the summary has no URL anybody outside the
/// account could open.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    mut monthly_summary: MonthlySummary,
    request: Request,
) -> laravel::Result<Redirect> {
    owned_by(&monthly_summary, &user)?;
    monthly_summary.mint_share_token().await?;

    Ok(back(&request))
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    mut monthly_summary: MonthlySummary,
    request: Request,
) -> laravel::Result<Redirect> {
    owned_by(&monthly_summary, &user)?;
    monthly_summary.revoke_share_token().await?;

    Ok(back(&request))
}
