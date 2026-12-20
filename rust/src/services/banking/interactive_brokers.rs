//! `InteractiveBrokersClient`, `InteractiveBrokersBalanceSyncService` and
//! `InteractiveBrokersSyncer`: an Interactive Brokers account's daily net asset value, read from a
//! Flex statement.
//!
//! Flex is a two-step pull: `SendRequest` answers a reference code, and `GetStatement` the XML once
//! IB has generated it. IB answers `200` even to a failure, which it reports inside the XML, so the
//! client turns its codes into the failures the sync job acts on: a 401 for the credentials, a 429
//! for throttling, a transient failure for anything worth retrying.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use roxmltree::{Document, Node};
use serde_json::{Value, json};

use super::indexa_capital::{last_synced_date, write_balance};
use super::{BankingError, TransientFailure, transport};
use crate::enums::BankingProvider;
use crate::models::{Account, BankingConnection};
use crate::rules::php_float_cast;
use crate::support::{money, php_str, sleep};

const BASE_URL: &str = "https://ndcdyn.interactivebrokers.com/AccountManagement/FlexWebService";
const VERSION: &str = "3";
const PROVIDER: BankingProvider = BankingProvider::InteractiveBrokers;
const MAX_STATEMENT_ATTEMPTS: u32 = 5;
const STATEMENT_RETRY_SECONDS: i64 = 3;

/// One IB account of a Flex statement.
#[derive(Clone, Debug, PartialEq)]
pub struct FlexAccount {
    pub account_id: String,
    /// Empty when the statement doesn't say.
    pub currency: String,
    /// The net asset value of each day, by `YYYY-MM-DD`.
    pub nav_by_date: BTreeMap<String, f64>,
    /// The cost basis of the open positions plus the cash of the latest day, when there are
    /// positions: only the latest day's is known.
    pub invested_amount: Option<f64>,
}

/// The accounts of a statement, by IB account id, in the order the statement lists them.
pub type FlexStatement = IndexMap<String, FlexAccount>;

pub struct InteractiveBrokersClient {
    token: String,
    query_id: String,
}

impl InteractiveBrokersClient {
    #[must_use]
    pub fn new(token: impl Into<String>, query_id: impl Into<String>) -> Self {
        Self {
            token: token.into(),
            query_id: query_id.into(),
        }
    }

    /// `fetchStatement()`: requests the Flex statement, polls until IB has generated it, and reads
    /// one entry per account.
    ///
    /// # Errors
    ///
    /// IB failing, as the module says.
    pub async fn fetch_statement(&self) -> Result<FlexStatement, BankingError> {
        let reference_code = self.send_request().await?;
        let xml = self.get_statement(&reference_code).await?;

        Ok(parse_statement(&Document::parse(&xml).map_err(|_| unreadable())?))
    }

    async fn send_request(&self) -> Result<String, BankingError> {
        let body = self.fetch_xml("SendRequest", &self.query_id).await?;
        let document = Document::parse(&body).map_err(|_| unreadable())?;
        let root = document.root_element();
        if text(child(root, "Status")) != "Success" {
            return Err(error_for(
                &text(child(root, "ErrorCode")),
                &text(child(root, "ErrorMessage")),
            ));
        }
        let reference_code = text(child(root, "ReferenceCode"));
        if reference_code.is_empty() {
            return Err(transient(
                "Interactive Brokers did not return a reference code".into(),
                None,
            ));
        }

        Ok(reference_code)
    }

    /// The statement's XML, asked again every few seconds while IB is still generating it.
    async fn get_statement(&self, reference_code: &str) -> Result<String, BankingError> {
        for attempt in 1..=MAX_STATEMENT_ATTEMPTS {
            let body = self.fetch_xml("GetStatement", reference_code).await?;
            let document = Document::parse(&body).map_err(|_| unreadable())?;
            let root = document.root_element();
            if root.tag_name().name() == "FlexQueryResponse" {
                return Ok(body);
            }
            let code = text(child(root, "ErrorCode"));
            let message = text(child(root, "ErrorMessage"));
            if !is_still_generating(&code, &message) {
                return Err(error_for(&code, &message));
            }
            if attempt < MAX_STATEMENT_ATTEMPTS {
                sleep::seconds(STATEMENT_RETRY_SECONDS).await;
            }
        }

        Err(transient(
            "Interactive Brokers statement was not ready in time".into(),
            Some("1019"),
        ))
    }

    /// One Flex call, its transport failures translated: a timeout or a 5xx is transient, any other
    /// failed status stays raw. What IB reports inside the XML is the callers' to read.
    async fn fetch_xml(&self, endpoint: &str, query: &str) -> Result<String, BankingError> {
        // Built by hand to encode as Guzzle does (RFC 3986: a space is `%20`, not `+`).
        let path = format!(
            "/{endpoint}?t={}&q={}&v={VERSION}",
            php_str::rawurlencode(&self.token),
            php_str::rawurlencode(query),
        );
        let response = transport::send(PROVIDER, transport::client(BASE_URL).get(path), None).await?;

        Ok(response.text().into_owned())
    }
}

/// `simplexml_load_string()` failing.
fn unreadable() -> BankingError {
    transient("Interactive Brokers returned an unreadable response".into(), None)
}

fn transient(message: String, provider_code: Option<&str>) -> BankingError {
    BankingError::Transient(TransientFailure {
        message,
        provider: Some("interactivebrokers".into()),
        status_code: None,
        provider_code: provider_code.map(ToOwned::to_owned),
        operation: None,
        response: None,
    })
}

/// IB is still generating the statement: worth asking again shortly, unless it is throttling.
fn is_still_generating(code: &str, message: &str) -> bool {
    let text = message.to_ascii_lowercase();
    if text.contains("too many") {
        return false;
    }

    ["1005", "1006", "1019"].contains(&code) || text.contains("in progress") || text.contains("try again shortly")
}

/// `throwForError()`: an IB failure as the failure the job acts on. IB's codes drift across its
/// endpoints, so its message decides too. Throttling comes first: its message says "from this
/// token", which would read as a credentials problem.
fn error_for(code: &str, message: &str) -> BankingError {
    tracing::warn!(code, message, "Interactive Brokers Flex error");
    let text = format!("{code} {message}").to_ascii_lowercase();
    // PHP's `?:`: a message of "0" is as good as none.
    let said = |fallback: &str| {
        if message.is_empty() || message == "0" {
            fallback.to_owned()
        } else {
            message.to_owned()
        }
    };
    if text.contains("too many") || code == "1018" {
        return BankingError::Raised {
            status: 429,
            body: said("Too many Flex requests"),
        };
    }
    if text.contains("token") || text.contains("invalid") || code == "1020" {
        return BankingError::Raised {
            status: 401,
            body: said("Invalid Flex token or query ID"),
        };
    }
    let message = if message.is_empty() {
        format!("Interactive Brokers error {code}")
    } else {
        message.to_owned()
    };

    transient(message, (!code.is_empty()).then_some(code))
}

/// `parseStatement()`: each account's daily NAV, and what it has invested.
fn parse_statement(document: &Document<'_>) -> FlexStatement {
    let mut accounts = FlexStatement::new();
    let Some(statements) = child(document.root_element(), "FlexStatements") else {
        return accounts;
    };

    for statement in children(statements, "FlexStatement") {
        let account_id = attribute(statement, "accountId");
        if account_id.is_empty() {
            continue;
        }
        let mut nav_by_date = BTreeMap::new();
        let mut cash_by_date = BTreeMap::new();
        if let Some(summary) = child(statement, "EquitySummaryInBase") {
            for row in children(summary, "EquitySummaryByReportDateInBase") {
                let total = attribute(row, "total");
                let Some(date) = normalize_date(&attribute(row, "reportDate")).filter(|_| !total.is_empty()) else {
                    continue;
                };
                nav_by_date.insert(date.clone(), php_float_cast(&total));
                cash_by_date.insert(date, php_float_cast(&attribute(row, "cash")));
            }
        }

        // Cost basis only exists on the current snapshot (the open positions), so it is known for
        // the latest day alone.
        let positions: Vec<Node<'_, '_>> = child(statement, "OpenPositions")
            .map(|open| children(open, "OpenPosition").collect())
            .unwrap_or_default();
        let cost_basis: f64 = positions
            .iter()
            .map(|position| {
                // `?: 1`: an attribute IB left empty still counts, as `0`.
                let fx_rate = position.attribute("fxRateToBase").map_or(1.0, php_float_cast);
                php_float_cast(&attribute(*position, "costBasisMoney")) * fx_rate
            })
            .sum();
        let invested_amount = match nav_by_date.keys().next_back() {
            Some(latest) if !positions.is_empty() => Some(cost_basis + cash_by_date[latest]),
            _ => None,
        };
        let currency = child(statement, "AccountInformation")
            .map(|information| attribute(information, "currency"))
            .unwrap_or_default();

        let account = FlexAccount {
            account_id: account_id.clone(),
            currency,
            nav_by_date,
            invested_amount,
        };
        accounts.insert(account_id, account);
    }

    accounts
}

/// A Flex date, `YYYYMMDD` or `YYYY-MM-DD`, as `YYYY-MM-DD`.
fn normalize_date(date: &str) -> Option<String> {
    let date = date.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    let bytes = date.as_bytes();
    if bytes.len() == 8 && digits(date) {
        return Some(format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..]));
    }
    if bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && digits(&date[..4])
        && digits(&date[5..7])
        && digits(&date[8..])
    {
        return Some(date.to_owned());
    }

    None
}

/// `$node->Name`: the first child element of that name.
fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|candidate| candidate.is_element() && candidate.tag_name().name() == name)
}

fn children<'a, 'input: 'a>(node: Node<'a, 'input>, name: &'a str) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(move |candidate| candidate.is_element() && candidate.tag_name().name() == name)
}

/// `(string) $node`: the element's own text, without its children's; empty for none.
fn text(node: Option<Node<'_, '_>>) -> String {
    node.map(|node| {
        node.children()
            .filter(Node::is_text)
            .filter_map(|text| text.text())
            .collect()
    })
    .unwrap_or_default()
}

/// `(string) $node['name']`: empty for a missing attribute.
fn attribute(node: Node<'_, '_>, name: &str) -> String {
    node.attribute(name).unwrap_or_default().to_owned()
}

/// Syncs the balances of every account of an Interactive Brokers connection from one statement:
/// IB caps how often a query runs. Its sync log carries no metadata.
///
/// # Errors
///
/// IB failing, or an account's sync.
pub async fn sync(connection: &BankingConnection, is_first_sync: bool) -> laravel::Result<Value> {
    let client = InteractiveBrokersClient::new(
        connection
            .api_token
            .as_ref()
            .map(|token| token.as_str().to_owned())
            .unwrap_or_default(),
        connection
            .api_secret
            .as_ref()
            .map(|query_id| query_id.as_str().to_owned())
            .unwrap_or_default(),
    );
    let statement = client.fetch_statement().await?;
    let accounts = connection.accounts().order_by(Account::id).get().await?;
    for account in &accounts {
        sync_balances(account, &statement, is_first_sync).await?;
    }

    Ok(json!([]))
}

/// `InteractiveBrokersBalanceSyncService::sync()`: every daily NAV of the account on a first sync,
/// and from the last recorded balance on after it. Only the latest day records the amount invested.
///
/// # Errors
///
/// The database.
pub async fn sync_balances(account: &Account, statement: &FlexStatement, is_first_sync: bool) -> laravel::Result<()> {
    let Some(external_id) = account
        .external_account_id
        .as_deref()
        .filter(|id| !id.is_empty() && *id != "0")
    else {
        return Ok(());
    };
    let Some(data) = statement.get(external_id).filter(|data| !data.nav_by_date.is_empty()) else {
        tracing::warn!(account_id = %account.id, external_account_id = external_id, "No Interactive Brokers data for account");

        return Ok(());
    };
    let latest = data.nav_by_date.keys().next_back();
    let since = last_synced_date(account, is_first_sync).await?;
    let mut count = 0;

    for (date, nav) in &data.nav_by_date {
        if since.as_deref().is_some_and(|since| date.as_str() < since) {
            continue;
        }
        let balance = money::to_minor(*nav, &account.currency_code);
        let invested = data
            .invested_amount
            .filter(|_| Some(date) == latest)
            .map(|invested| money::to_minor(invested, &account.currency_code));
        write_balance(account, date, balance, invested).await?;
        count += 1;
    }
    tracing::info!(account_id = %account.id, days_synced = count, since_date = ?since, "Synced Interactive Brokers balances");

    Ok(())
}
