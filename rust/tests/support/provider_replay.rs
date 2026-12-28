//! What the open-banking cross-checks share: the provider's canned replies as the fake gives them,
//! the page a response renders, the rows a query aggregates as JSON, comparing a step, and what
//! Kraken's, Binance's and Coinbase's signed requests carry.

use app::services::banking::transaction_settlement::is_unsettled;
use app::services::banking::{binance, kraken};
use laravel::db;
use laravel::http::client as http;
use serde_json::{Value, json};

/// A canned reply of a fixture as the fake gives it: a timeout, a raw body or JSON with its headers.
pub fn reply(answer: &Value) -> http::FakeHandler {
    match answer["kind"].as_str() {
        Some("timeout") => http::failed_connection(),
        Some("raw") => http::response()
            .status(status_of(answer))
            .body(answer["body"].as_str().unwrap_or_default().to_owned())
            .into(),
        _ => {
            let mut response = http::response().status(status_of(answer)).json(answer["json"].clone());
            for (name, value) in answer["headers"].as_object().into_iter().flatten() {
                response = response.header(name, value.as_str().unwrap_or_default());
            }
            response.into()
        }
    }
}

fn status_of(answer: &Value) -> u16 {
    u16::try_from(answer["status"].as_u64().unwrap_or(200)).expect("a status")
}

/// A fake answering with `answers` in order, and a 404 past them.
pub fn fake_replying(answers: &Value) -> http::HttpFake {
    replying(http::fake(), answers)
}

/// `fake` answering what its own patterns leave with `answers` in order, and a 404 past them.
pub fn replying(fake: http::HttpFake, answers: &Value) -> http::HttpFake {
    let mut replies = http::sequence();
    for answer in answers.as_array().expect("answers") {
        replies = replies.push(reply(answer));
    }

    fake.with("*", replies.when_empty(http::response().status(404).json(json!([]))))
}

/// The Inertia page an HTML response renders.
pub fn page_of(html: &str) -> Option<Value> {
    let start = html.find(r#"type="application/json">"#)? + r#"type="application/json">"#.len();
    let end = start + html[start..].find("</script>")?;

    serde_json::from_str(&html[start..end]).ok()
}

/// The rows a `CAST(JSON_ARRAYAGG(…) AS CHAR)` query aggregates.
///
/// # Errors
///
/// Fails when the query fails or doesn't answer JSON.
pub async fn rows(sql: String) -> laravel::Result<Vec<Value>> {
    let text: Option<String> = db::default_connection()?.query(db::AssertSqlSafe(sql)).scalar().await?;

    Ok(text
        .map(|text| serde_json::from_str(&text))
        .transpose()?
        .unwrap_or_else(|| json!([]))
        .as_array()
        .cloned()
        .unwrap_or_default())
}

/// Where every route that binds a model parts from the recording: the framework answers a missing
/// model with `Not Found` where the recording names it.
pub fn missing_model_message(rust: &Value, recorded: &Value) -> bool {
    recorded["status"] == 404
        && rust["status"] == 404
        && recorded["json"]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("No query results for model"))
        && rust["json"]["message"] == "Not Found"
}

/// The same for a route that doesn't match (an empty parameter): the recording names the route.
pub fn unmatched_route_message(rust: &Value, recorded: &Value) -> bool {
    recorded["status"] == 404
        && rust["status"] == 404
        && recorded["json"]["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("The route ") && message.ends_with(" could not be found."))
        && rust["json"]["message"] == "Not Found"
}

/// Records where `rust` parts from `recorded`, if it does.
pub fn compared(label: &str, rust: &Value, recorded: &Value, mismatches: &mut Vec<String>) {
    if let Some(difference) = super::first_difference(label, rust, recorded) {
        mismatches.push(difference);
    }
}

/// A form body as the fixture records it: without the nonce, which is each run's own.
pub fn without_nonce(body: &[u8]) -> String {
    let body = String::from_utf8_lossy(body);
    match body.strip_prefix("nonce=") {
        Some(rest) => {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            let rest = &rest[digits..];
            rest.strip_prefix('&').unwrap_or(rest).to_owned()
        }
        None => body.into_owned(),
    }
}

/// A URL as the fixtures record it: a Binance query's timestamp (the wall clock) and the signature
/// over it are each run's own, so the time reads `T` and the signature is left out.
pub fn unsigned_url(url: &str) -> String {
    let timestamp = regex::Regex::new(r"timestamp=\d+").expect("a pattern");
    let signature = regex::Regex::new(r"&signature=[0-9a-f]*$").expect("a pattern");

    signature
        .replace(&timestamp.replace(url, "timestamp=T"), "")
        .into_owned()
}

/// Whether a signed request signs what it carries with the secret: Kraken's API-Sign over a POST's
/// body and nonce, Binance's `signature` over the rest of a GET's query. `null` for an unsigned
/// request.
pub fn signed(request: &http::Request, secret: &str) -> Value {
    if request.method().as_str() == "POST" {
        return kraken_signed(request, secret);
    }
    let Some((query, signature)) = request
        .url()
        .split_once('?')
        .and_then(|(_, query)| query.rsplit_once("&signature="))
    else {
        return Value::Null;
    };

    json!(binance::sign(query, secret) == signature)
}

fn kraken_signed(request: &http::Request, secret: &str) -> Value {
    let body = String::from_utf8_lossy(request.body());
    let nonce = body
        .strip_prefix("nonce=")
        .map(|rest| rest.split('&').next().unwrap_or_default())
        .unwrap_or_default();
    let path = request.url().split("api.kraken.com").nth(1).unwrap_or_default();
    let expected = kraken::sign(path, nonce.parse().unwrap_or_default(), &body, secret);

    json!(request.header("API-Sign") == Some(expected.as_str()))
}

/// What a Coinbase request's JWT says, as the fixtures record it: its header and claims (the nonce
/// and the times only by their shape), and whether its signature verifies with the key's public
/// half, `public_key` in hex (a P-256 point or an Ed25519 key). `null` without one.
pub fn jwt_of(request: &http::Request, public_key: &Value) -> Value {
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use ring::signature::{ECDSA_P256_SHA256_FIXED, ED25519, UnparsedPublicKey};

    let token = request
        .header("Authorization")
        .and_then(|header| header.strip_prefix("Bearer "))
        .unwrap_or_default();
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Value::Null;
    }
    let decoded = |part: &str| -> Value {
        URL_SAFE_NO_PAD
            .decode(part)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null)
    };
    let (header, claims) = (decoded(parts[0]), decoded(parts[1]));
    let signature = URL_SAFE_NO_PAD.decode(parts[2]).unwrap_or_default();
    let message = format!("{}.{}", parts[0], parts[1]);
    let public = public_key.as_str().and_then(|key| hex::decode(key).ok());
    let verified = match (header["alg"].as_str(), public) {
        (Some("ES256"), Some(public)) if public.len() == 65 => UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public)
            .verify(message.as_bytes(), &signature)
            .is_ok(),
        (Some("EdDSA"), Some(public)) if public.len() == 32 => UnparsedPublicKey::new(&ED25519, public)
            .verify(message.as_bytes(), &signature)
            .is_ok(),
        _ => false,
    };
    let keys = |value: &Value| -> Vec<String> {
        value
            .as_object()
            .map(|object| object.keys().cloned().collect())
            .unwrap_or_default()
    };
    let nonce = header["nonce"]
        .as_str()
        .is_some_and(|nonce| nonce.len() == 32 && nonce.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or_default());
    let nbf = claims["nbf"].as_i64().unwrap_or_default();

    json!({
        "header": keys(&header),
        "typ": header["typ"],
        "alg": header["alg"],
        "kid": header["kid"],
        "nonce": nonce,
        "claims": keys(&claims),
        "sub": claims["sub"],
        "iss": claims["iss"],
        "uri": claims["uri"],
        "ttl": claims["exp"].as_i64().unwrap_or_default() - nbf,
        "fresh": (nbf - now).abs() <= 30,
        "verified": verified,
    })
}

/// Whether the daily balances the Enable Banking replies of a step lead to part from the recorded
/// ones on purpose. The recording kept the balance after the last transaction it saw on each day,
/// which is wrong for banks that list newest first, pending and foreign-currency ones included; let
/// the transactions overwrite the balance the bank itself gave in the same run; and left a row the
/// backwards walk had derived marked derived when it overwrote it. The app keeps the day's closing
/// balance (or none, when the settled transactions don't settle it), leaves the bank's balance of
/// the run alone, and marks what it stores as the bank's word. So a step differs when a day with a
/// transaction with a balance lists another transaction, or is also the day of a balance the bank
/// gave, or one of `derived_days`, the days that held a derived balance before the step; or when a
/// transaction with a balance is unsettled or not in the account's `currency`.
pub fn closes_days_unlike_the_recording(answers: &Value, derived_days: &[Value], currency: &str) -> bool {
    let today = laravel::now().date().to_string();
    let day_of = |date: Option<&Value>| match date.and_then(Value::as_str) {
        Some(date) => date.chars().take(10).collect::<String>(),
        None => today.clone(),
    };
    // Per day: how many transactions are listed, and whether one has a balance.
    let mut movements: std::collections::HashMap<String, (usize, bool)> = std::collections::HashMap::new();
    let mut stated: Vec<String> = derived_days.iter().map(|day| day_of(Some(day))).collect();
    for reply in answers.as_array().into_iter().flatten() {
        let listed = |key: &str| -> Vec<Value> {
            match &reply["json"][key] {
                Value::Array(items) => items.clone(),
                Value::Object(items) => items.values().cloned().collect(),
                _ => Vec::new(),
            }
        };
        for transaction in listed("transactions") {
            let date = ["booking_date", "transaction_date", "value_date"]
                .into_iter()
                .map(|key| &transaction[key])
                .find(|date| !date.is_null());
            let day = movements.entry(day_of(date)).or_default();
            day.0 += 1;
            let after = &transaction["balance_after_transaction"];
            if after.as_object().is_some_and(|after| !after.is_empty()) && !after["amount"].is_null() {
                let foreign = transaction["transaction_amount"]["currency"]
                    .as_str()
                    .is_some_and(|own| own != currency);
                if foreign || is_unsettled(&transaction) {
                    return true;
                }
                day.1 = true;
            }
        }
        for balance in listed("balances") {
            stated.push(day_of(balance.get("reference_date").filter(|date| !date.is_null())));
        }
    }

    movements
        .iter()
        .any(|(day, (listed, has_balance))| *has_balance && (*listed > 1 || stated.contains(day)))
}

/// The days holding a derived balance of the accounts `accounts` (a SQL condition on `account_id`)
/// names, for [`closes_days_unlike_the_recording`].
///
/// # Errors
///
/// Fails when the query fails.
pub async fn derived_days(accounts: &str) -> laravel::Result<Vec<Value>> {
    rows(format!(
        "SELECT CAST(COALESCE(JSON_ARRAYAGG(balance_date), JSON_ARRAY()) AS CHAR) FROM account_balances \
         WHERE derived = 1 AND account_id {accounts}"
    ))
    .await
}
