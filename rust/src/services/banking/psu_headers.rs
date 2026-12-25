//! `App\Services\Banking\PsuHeaders` and `PsuHeaderRequirements`: the end user's own request headers,
//! which tell a bank that a fetch is made while they are online, and the ones each bank asks for.

use std::collections::{BTreeMap, HashMap};

use laravel::cache;
use laravel::http::Request;
use laravel::time::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::enable_banking::{EnableBankingProvider, Institution};
use crate::models::BankingConnection;

/// How long after the user's request a sync may still claim they are present.
const FRESH_FOR_MINUTES: i64 = 10;

/// Long enough for any real browser's value, short enough that a crafted one can't bloat the job.
const MAX_VALUE_LENGTH: usize = 512;

/// Request header to the `Psu-*` header Enable Banking expects for it, in the provider's own
/// spelling (`Psu-Accept-language`).
const FORWARDED: [(&str, &str); 6] = [
    ("user-agent", "Psu-User-Agent"),
    ("referer", "Psu-Referer"),
    ("accept", "Psu-Accept"),
    ("accept-charset", "Psu-Accept-Charset"),
    ("accept-encoding", "Psu-Accept-Encoding"),
    ("accept-language", "Psu-Accept-language"),
];

/// What the user's browser sent when they opened the app, and when. A data request carrying these is
/// an online fetch, which a bank doesn't count against the four a day it allows unattended; a fetch
/// the schedule starts must send none. A sync that runs long after the user left can't use them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PsuHeaders {
    pub headers: BTreeMap<String, String>,
    #[serde(rename = "capturedAt")]
    pub captured_at: Timestamp,
}

impl PsuHeaders {
    #[must_use]
    pub fn from_request(request: &Request) -> Self {
        let forwarded = FORWARDED.into_iter().filter_map(|(name, psu_name)| {
            let value = request.header(name)?;
            // Our own query strings carry searches and filters: not the bank's business.
            let value = if name == "referer" {
                value.split('?').next()?
            } else {
                value
            };

            Some((psu_name, value.to_owned()))
        });
        let headers = [("Psu-Ip-Address", request.ip().to_string())]
            .into_iter()
            .chain(forwarded)
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| (name.to_owned(), value.chars().take(MAX_VALUE_LENGTH).collect()))
            .collect();

        Self {
            headers,
            captured_at: laravel::now().timestamp(),
        }
    }

    #[must_use]
    pub fn is_fresh(&self) -> bool {
        self.captured_at > laravel::now().timestamp() - FRESH_FOR_MINUTES.minutes()
    }

    /// Whether every header a bank requires is here: Enable Banking takes all of them or none, and
    /// answers a partial set with a 422 `PSU_HEADER_NOT_PROVIDED`.
    #[must_use]
    pub fn covers(&self, required: &[String]) -> bool {
        required
            .iter()
            .all(|name| self.headers.keys().any(|present| present.eq_ignore_ascii_case(name)))
    }
}

/// The headers the connection's bank requires of an online fetch, from the `required_psu_headers` of
/// `GET /aspsps`, kept a day per country. `None` when they can't be known (the bank isn't listed, or
/// the list can't be fetched), which means "don't attempt an online fetch", never "send nothing".
pub async fn required_by_bank_of(
    connection: &BankingConnection,
    provider: &EnableBankingProvider,
) -> Option<Vec<String>> {
    let country = connection.aspsp_country.as_str();
    if country.is_empty() || connection.aspsp_name.is_empty() {
        return None;
    }

    let by_bank: laravel::Result<HashMap<String, Vec<String>>> = cache::remember(
        &format!("enablebanking:required-psu-headers:{country}"),
        24.hours(),
        async || Ok(by_bank(&provider.institutions(country).await?)),
    )
    .await;

    match by_bank {
        Ok(mut by_bank) => by_bank.remove(&connection.aspsp_name),
        Err(error) => {
            laravel::report(error);
            None
        }
    }
}

/// A bank can be listed once per authorisation method, so its entries are merged.
fn by_bank(institutions: &[Institution]) -> HashMap<String, Vec<String>> {
    let mut by_bank: HashMap<String, Vec<String>> = HashMap::new();
    for institution in institutions {
        let required = by_bank
            .entry(institution["name"].as_str().unwrap_or_default().to_owned())
            .or_default();
        let listed = institution["required_psu_headers"].as_array().into_iter().flatten();
        for header in listed.filter_map(Value::as_str).filter(|header| !header.is_empty()) {
            if !required.iter().any(|known| known == header) {
                required.push(header.to_owned());
            }
        }
    }

    by_bank
}
