//! `App\Services\Banking\TransactionFingerprint`: the key an Enable Banking transaction is
//! deduplicated on, even when the bank sends no stable id for it.
//!
//! The bank's `transaction_id` keys it when there is one, then its `entry_reference`, then a hash of
//! its content. A positional reference (`2026-01-02.3`) is no key: some banks only fill it in on a
//! later sync. Two same-day transactions with byte-identical content collapse to one row, the
//! trade-off PHP documents.

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::transaction_settlement::canonical_card_code;
use crate::support::money::php_float_string;

/// Banks whose ids can't identify a transaction, because they mint new ones on every delivery: by
/// lowercased name, for every country or only the listed ones. N26 everywhere, and Bankinter in
/// Portugal (#1058).
const UNSTABLE_ID_BANKS: [(&str, Option<&[&str]>); 2] = [("n26", None), ("bankinter", Some(&["PT"]))];

/// Why a payload can't be fingerprinted: PHP's "Array to string conversion", turned into an error.
#[derive(Debug)]
pub struct UnhashableField;

impl std::fmt::Display for UnhashableField {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Array to string conversion")
    }
}

impl std::error::Error for UnhashableField {}

/// The fingerprint of a transaction of `bank_name`'s, connected in `country`.
///
/// # Errors
///
/// A field it hashes is a list or an object, which PHP can't turn into a string.
pub fn for_transaction(
    data: &Value,
    bank_name: Option<&str>,
    country: Option<&str>,
) -> Result<String, UnhashableField> {
    let content_only = has_unstable_ids(bank_name, country);

    if !content_only && !data["transaction_id"].is_null() {
        return hash(&[text("transaction_id"), data["transaction_id"].clone()]);
    }
    if let Some(reference) = present(&data["entry_reference"])
        && !content_only
        && !reference.as_str().is_some_and(is_positional_reference)
    {
        return hash(&[text("entry_reference"), reference.clone()]);
    }

    let card_code = card_code(data)?;
    let card_code = if content_only {
        canonical_card_code(card_code)
    } else {
        card_code
    };
    let fields = [
        &data["booking_date"],
        &data["transaction_amount"]["amount"],
        &data["transaction_amount"]["currency"],
        &data["credit_debit_indicator"],
        &data["creditor"]["name"],
        &data["debtor"]["name"],
        &data["creditor_account"]["iban"],
        &data["debtor_account"]["iban"],
        &data["debtor_account"]["other"]["identification"],
        &data["creditor_account"]["other"]["identification"],
    ];
    let mut parts: Vec<Value> = fields.into_iter().map(or_empty).collect();
    parts.extend(card_code.map(Value::String));
    parts.push(or_empty(&data["reference_number"]));
    parts.push(remittance(&data["remittance_information"])?);

    hash(&parts)
}

fn has_unstable_ids(bank_name: Option<&str>, country: Option<&str>) -> bool {
    let Some(bank_name) = bank_name else {
        return false;
    };
    let bank_name = bank_name.to_lowercase();

    UNSTABLE_ID_BANKS.iter().any(|(name, countries)| {
        *name == bank_name
            && countries.is_none_or(|countries| country.is_some_and(|country| countries.contains(&country)))
    })
}

/// `{booking_date}.{index}`: a reference that names a position, not a transaction.
fn is_positional_reference(reference: &str) -> bool {
    let Some((date, index)) = reference.split_once('.') else {
        return false;
    };
    let date = date.as_bytes();

    date.len() == 10
        && date.iter().enumerate().all(|(position, byte)| match position {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
        && !index.is_empty()
        && index.bytes().all(|byte| byte.is_ascii_digit())
}

/// The card payment code and its sub-code, each `''` when missing.
fn card_code(data: &Value) -> Result<[String; 2], UnhashableField> {
    let code = &data["bank_transaction_code"];

    Ok([string(&or_empty(&code["code"]))?, string(&or_empty(&code["sub_code"]))?])
}

/// The remittance lines joined by `|`, or the text when the bank sent one string.
fn remittance(value: &Value) -> Result<Value, UnhashableField> {
    match value {
        Value::Null => Ok(text("")),
        Value::String(_) => Ok(value.clone()),
        Value::Array(lines) => Ok(Value::String(
            lines.iter().map(string).collect::<Result<Vec<_>, _>>()?.join("|"),
        )),
        Value::Object(lines) => Ok(Value::String(
            lines.values().map(string).collect::<Result<Vec<_>, _>>()?.join("|"),
        )),
        // PHP's `array|string` parameter takes a scalar as a string.
        Value::Bool(_) | Value::Number(_) => Ok(Value::String(string(value)?)),
    }
}

fn hash(parts: &[Value]) -> Result<String, UnhashableField> {
    let joined = parts.iter().map(string).collect::<Result<Vec<_>, _>>()?.join("\x1f");

    Ok(format!("fp_{}", hex::encode(Sha256::digest(joined.as_bytes()))))
}

/// `strval()` of a decoded JSON value.
pub(super) fn string(value: &Value) -> Result<String, UnhashableField> {
    match value {
        Value::Null => Ok(String::new()),
        Value::Bool(flag) => Ok(if *flag { "1".to_owned() } else { String::new() }),
        Value::Number(number) if number.is_f64() => Ok(php_float_string(number.as_f64().unwrap_or_default())),
        Value::Number(number) => Ok(number.to_string()),
        Value::String(text) => Ok(text.clone()),
        Value::Array(_) | Value::Object(_) => Err(UnhashableField),
    }
}

/// `$value ?? ''`.
fn or_empty(value: &Value) -> Value {
    present(value).cloned().unwrap_or_else(|| text(""))
}

/// The value unless it is missing or null, as `??` reads it.
fn present(value: &Value) -> Option<&Value> {
    (!value.is_null()).then_some(value)
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_positional_reference_is_a_date_and_an_index() {
        assert!(is_positional_reference("2026-01-02.3"));
        assert!(is_positional_reference("2026-01-02.30"));
        assert!(!is_positional_reference("2026-01-02."));
        assert!(!is_positional_reference("2026-01-02.3a"));
        assert!(!is_positional_reference("REF-1"));
    }

    #[test]
    fn the_content_hash_reads_floats_as_php_writes_them() {
        let integral = json!({"transaction_amount": {"amount": 12.0}});
        let text = json!({"transaction_amount": {"amount": "12"}});

        assert_eq!(
            for_transaction(&integral, None, None).ok(),
            for_transaction(&text, None, None).ok()
        );
    }
}
