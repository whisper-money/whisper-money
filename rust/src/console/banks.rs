//! The bank catalogue's commands: `banks:check-logos`, weekly, and `banks:sync-institutions`, run by
//! hand to refresh the public integrations page.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use laravel::console::{Console, command};
use laravel::http::client::{self as http, Error, PendingRequest, Response};
use laravel::mail;
use laravel::model::update;
use laravel::time::ToSpan;
use serde_json::{Map, Value, json};

use super::console_output;
use crate::config::accounts::Accounts;
use crate::mail::banking::{BrokenBankLogosReportEmail, ClearedLogo};
use crate::models::Bank;
use crate::models::concerns::SoftDeletes;
use crate::services::banking::bank_logo;
use crate::services::banking::enable_banking::EnableBankingProvider;
use crate::services::marketing::content;
use crate::services::marketing::integrations_page::{CATALOGUE, TEST_INSTITUTION, committed_counts};
use crate::support::json_encoding::{self, Flags};
use crate::support::strings;

/// Below this, a country is too small for a drop to mean anything.
const COLLAPSE_FLOOR: usize = 5;

/// Guzzle's default, which PHP's check goes out with. A logo is cleared on the server's first
/// refusal, so a CDN that knows PHP's client must not meet a new one.
pub(super) const USER_AGENT: &str = "GuzzleHttp/8";

/// Validate bank logo URLs and clear broken links
// @parity command:banks:check-logos
#[command("banks:check-logos")]
pub async fn check_bank_logos(console: &mut Console) -> laravel::Result<u8> {
    let banks = Bank::query()
        .filter(Bank::logo.is_not_null() & Bank::not_deleted())
        .get()
        .await?;
    if banks.is_empty() {
        console_output::info(console, "No bank logos found to validate.");
        return Ok(0);
    }

    let public = public_directory()?;

    let mut updated_banks = Vec::new();
    for mut bank in banks {
        let logo = bank.logo.clone().unwrap_or_default();
        if has_working_image(&logo, &public).await? {
            continue;
        }

        update!(bank { logo: None::<String> }).await?;
        console_output::warn(console, &format!("Cleared broken logo for {}.", bank.name));
        updated_banks.push(ClearedLogo {
            id: bank.id,
            name: bank.name,
            previous_logo: logo,
        });
    }

    if updated_banks.is_empty() {
        console_output::info(console, "All bank logos are valid.");
        return Ok(0);
    }
    console_output::info(
        console,
        &format!("Cleared broken logos for {} bank(s).", updated_banks.len()),
    );

    let admin_emails = Accounts::current().await?.admin_emails;
    if admin_emails.is_empty() {
        console_output::warn(console, "ADMIN_EMAIL is not configured. Skipping report email.");
        return Ok(0);
    }

    mail::to(admin_emails.clone())
        .send(BrokenBankLogosReportEmail { updated_banks })
        .await?;
    console_output::info(
        console,
        &format!("Sent broken logo report to {}.", admin_emails.join(", ")),
    );

    Ok(0)
}

/// PHP always knows its own `public/`; here it hangs from `APP_BASE_PATH`. With that one wrong, every
/// local logo would read as missing and be cleared, and a new one be stored where nobody serves it.
pub(super) fn public_directory() -> laravel::Result<PathBuf> {
    let public = laravel::config().app.base_path.join("public");
    if !public.is_dir() {
        return Err(laravel::Error::msg(format!(
            "{} is not a directory: check APP_BASE_PATH. No logo was checked or changed.",
            public.display()
        )));
    }

    Ok(public)
}

/// Whether a logo is one we keep and still shows: a local one by its file, a remote one by what its
/// server answers. One we don't keep is never requested.
async fn has_working_image(logo: &str, public: &Path) -> laravel::Result<bool> {
    if !bank_logo::is_accepted(logo).await? {
        return Ok(false);
    }
    if logo.starts_with('/') {
        return Ok(public.join(logo.trim_start_matches('/')).is_file());
    }

    let Some(head) = answered(asking(http::head(logo)).send().await)? else {
        return Ok(false);
    };
    if head.successful() && is_image(&head) {
        return Ok(true);
    }
    if head.failed() && head.status().as_u16() != 405 {
        return Ok(false);
    }

    Ok(answered(asking(http::get(logo)).send().await)?
        .is_some_and(|response| response.successful() && is_image(&response)))
}

/// Redirects aren't followed, so the only URLs fetched are the ones we keep.
fn asking(request: PendingRequest) -> PendingRequest {
    request
        .user_agent(USER_AGENT)
        .timeout(10.seconds())
        .configure_transport(|transport| transport.redirect(http::reqwest::redirect::Policy::none()))
}

/// The response, or none when the server can't be reached or the URL can't be requested, which
/// PHP's client reports as a `ConnectionException` too.
fn answered(result: Result<Response, Error>) -> laravel::Result<Option<Response>> {
    match result {
        Ok(response) => Ok(Some(response)),
        Err(Error::Invalid(error)) if error.is_stray() => Err(Error::Invalid(error).into()),
        Err(_) => Ok(None),
    }
}

fn is_image(response: &Response) -> bool {
    let content_type = response.header("Content-Type").unwrap_or_default().to_lowercase();

    content_type.starts_with("image/") || content_type.contains("application/octet-stream")
}

/// Refresh the committed bank catalogue for the public integrations page
// @parity command:banks:sync-institutions
#[command("banks:sync-institutions")]
pub async fn sync_bank_institutions(
    /// Write somewhere other than the committed catalogue, relative to the project root
    #[arg(long)]
    path: Option<String>,
    /// Write even when a country loses most of its banks
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let provider = EnableBankingProvider::configured().await?;
    let mut countries = Map::new();
    let mut total = 0;
    for country in content().countries.keys() {
        let banks = listed(&provider.institutions(country).await?);
        console.line(format!("{country}: {}", banks.len()));
        total += banks.len();
        countries.insert(country.clone(), Value::Array(banks));
    }

    let collapsed = collapsed_countries(&countries);
    if !collapsed.is_empty() && !force {
        console_output::error(console, &format!("Refusing to write: {}.", collapsed.join(", ")));
        console.line(
            "This is what a restricted provider app looks like — check the credentials, or pass --force if the loss is real.",
        );
        return Ok(1);
    }

    let relative_path = path
        .filter(|path| !path.is_empty() && path != "0")
        .unwrap_or_else(|| CATALOGUE.to_owned());
    let file = laravel::config()
        .app
        .base_path
        .join(relative_path.trim_start_matches('/'));
    if let Some(directory) = file.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let country_count = countries.len();
    let catalogue = json!({
        "generated_by": "cargo run -- banks:sync-institutions",
        "generated_at": laravel::now().date().to_string(),
        "source": "EnableBanking GET /aspsps?country=XX&psu_type=personal",
        "countries": countries,
    });
    let flags = Flags {
        unescaped_slashes: true,
        unescaped_unicode: true,
        pretty_print: true,
    };
    std::fs::write(&file, json_encoding::encode_with(&catalogue, flags) + "\n")?;

    console_output::info(
        console,
        &format!("Wrote {total} banks across {country_count} countries to {relative_path}."),
    );

    Ok(0)
}

/// A country's banks as the page lists them: named, without the provider's test bank, by name. The
/// provider can name one twice, once per authorisation method it supports; the first one stays.
fn listed(institutions: &[Value]) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut banks: Vec<(&str, &Value)> = institutions
        .iter()
        .filter_map(|bank| Some((bank["name"].as_str()?, &bank["logo"])))
        .filter(|(name, _)| !name.is_empty() && *name != "0" && !name.contains(TEST_INSTITUTION))
        .filter(|(name, _)| seen.insert(*name))
        .collect();
    banks.sort_by(|(left, _), (right, _)| strings::natural_case_cmp(left, right));

    banks
        .into_iter()
        .map(|(name, logo)| {
            let logo = logo.as_str().filter(|logo| !logo.is_empty() && *logo != "0");
            json!({ "name": name, "logo": logo })
        })
        .collect()
}

/// Countries that just lost more than half their banks against the committed file. A restricted
/// provider app returns a near-empty catalogue rather than an error, which is how a page promising
/// a bank list ends up promising two banks; that has happened, so it is worth refusing to overwrite.
fn collapsed_countries(countries: &Map<String, Value>) -> Vec<String> {
    committed_counts()
        .into_iter()
        .filter_map(|(code, before)| {
            let after = countries.get(&code).and_then(Value::as_array).map_or(0, Vec::len);

            (before >= COLLAPSE_FLOOR && after * 2 < before)
                .then(|| format!("{code} went from {before} banks to {after}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use laravel::http::client as http;
    use laravel::testing::prelude::*;

    use super::{answered, asking};

    /// Over a real socket: the HTTP fake never follows a redirect, whatever the client is told.
    #[laravel::test(app = crate::testing::create)]
    async fn a_logo_hosts_redirect_is_not_followed(_app: Application) -> laravel::Result<()> {
        let host = TcpListener::bind("127.0.0.1:0")?;
        let logo = format!("http://{}/logo.png", host.local_addr()?);
        std::thread::spawn(move || {
            for mut connection in host.incoming().map_while(Result::ok) {
                let mut asked = String::new();
                let mut lines = BufReader::new(&connection);
                lines.read_line(&mut asked).expect("a request");
                let mut header = String::new();
                while lines.read_line(&mut header).is_ok_and(|read| read > 2) {
                    header.clear();
                }
                let answer = if asked.contains("/logo.png") {
                    "302 Found\r\nlocation: /elsewhere.png"
                } else {
                    "200 OK\r\ncontent-type: image/png"
                };
                write!(
                    connection,
                    "HTTP/1.1 {answer}\r\nconnection: close\r\ncontent-length: 0\r\n\r\n"
                )
                .expect("the answer");
            }
        });

        for request in [http::head(&logo), http::get(&logo)] {
            let response = answered(asking(request).send().await)?.expect("an answer");
            assert_eq!(response.status().as_u16(), 302);
        }

        Ok(())
    }
}
