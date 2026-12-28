//! `App\Support\BankLogo`: which bank logo URLs we keep.
//!
//! A logo is accepted when it is a file we serve under `/images/banks/logos/`, one uploaded to this
//! app's public disk under `banks/logos/`, or an https URL on a listed host whose path starts with
//! that host's prefix. Logos taken from a connection and `banks:check-logos` go through here, so they
//! agree on one list.

use std::collections::BTreeMap;

use crate::http::app_url;
use crate::parity;
use crate::support::strings::rawurldecode;
use crate::support::url_parts::{self, UrlParts};

const LOCAL_PATH_PREFIX: &str = "/images/banks/logos/";

/// Where a logo URL may point, as host and path prefix.
// @parity config:banking.logo_hosts
fn default_logo_hosts() -> BTreeMap<String, String> {
    [
        ("enablebanking.com", "/"),
        ("cdn-logos.gocardless.com", "/"),
        ("whisper.money", "/"),
        ("storage.googleapis.com", "/gc-prd-institution_icons-production/"),
    ]
    .map(|(host, prefix)| (host.to_owned(), prefix.to_owned()))
    .into()
}

/// Whether we keep the logo.
///
/// # Errors
///
/// Fails when a parity test's config can't be read.
pub async fn is_accepted(logo: &str) -> laravel::Result<bool> {
    if logo.starts_with('/') {
        return Ok(logo.starts_with(LOCAL_PATH_PREFIX) && !logo.contains("..") && !logo.contains('\\'));
    }

    Ok(is_uploaded(logo).await? || is_on_a_listed_host(logo).await?)
}

/// The logo when it is accepted, otherwise none.
///
/// # Errors
///
/// Fails when a parity test's config can't be read.
pub async fn accepted(logo: Option<&str>) -> laravel::Result<Option<String>> {
    match logo {
        Some(logo) if is_accepted(logo).await? => Ok(Some(logo.to_owned())),
        _ => Ok(None),
    }
}

/// The URL of a file on the public disk, on `APP_URL` as PHP has it. The disk's own `url()` takes the
/// request's host, which the client can choose.
///
/// # Errors
///
/// Fails when a parity test's config can't be read.
pub async fn uploaded_url(path: &str) -> laravel::Result<String> {
    app_url(&format!("/storage/{path}")).await
}

/// A logo the user uploaded or `banks:set-logo` stored.
async fn is_uploaded(logo: &str) -> laravel::Result<bool> {
    Ok(logo.starts_with(&uploaded_url("banks/logos/").await?) && !rawurldecode(logo).contains(".."))
}

async fn is_on_a_listed_host(logo: &str) -> laravel::Result<bool> {
    if !url_parts::is_valid(logo) {
        return Ok(false);
    }
    let Some(url) = UrlParts::parse(logo) else {
        return Ok(false);
    };
    if !url.scheme.is_some_and(|scheme| scheme.eq_ignore_ascii_case("https"))
        || url.user.is_some()
        || url.pass.is_some()
        || url.port.is_some()
    {
        return Ok(false);
    }

    let hosts = parity::config("banking.logo_hosts", default_logo_hosts).await?;
    let Some(prefix) = hosts.get(&url.host.unwrap_or_default().to_lowercase()) else {
        return Ok(false);
    };
    let path = path_of(logo);

    Ok(path.starts_with(prefix) && !rawurldecode(path).contains(".."))
}

/// The path of a `scheme://host…` URL, `/` when it has none.
fn path_of(url: &str) -> &str {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let without_query = after_scheme.split(['?', '#']).next().unwrap_or_default();

    without_query.find('/').map_or("/", |start| &without_query[start..])
}
