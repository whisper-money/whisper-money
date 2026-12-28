//! `App\Services\Banking\Formatters\AccountNameFormatter`: `name` is whose account it is (Sabadell
//! sends the holder for every account), `product` what the bank calls it, which is what the user
//! recognises from the consent screen.

use serde_json::Value;

use crate::support::{strings, loose_casts};

/// What to call an account a bank just handed over. The bank's
/// `product` before the holder's `name`, a shouted one title-cased, then the IBAN as written, then
/// `fallback`.
pub fn format(account: &Value, fallback: &str) -> String {
    let candidate = ["product", "name"]
        .iter()
        .map(|key| cast_to_string(account.get(*key)).trim().to_owned())
        .find(|candidate| !candidate.is_empty());
    if let Some(name) = candidate {
        return if name.chars().any(char::is_lowercase) {
            name
        } else {
            strings::title(&name)
        };
    }

    let iban = cast_to_string(account.pointer("/account_id/iban")).trim().to_owned();
    if iban.is_empty() { fallback.to_owned() } else { iban }
}

/// `(string)` of a field, an absent one or an array as `""`.
fn cast_to_string(value: Option<&Value>) -> String {
    value.and_then(loose_casts::string).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::format as account_name;

    #[test]
    fn names_an_account_as_the_bank_does() {
        assert_eq!(
            account_name(&json!({"product": "CUENTA EXPANSION", "name": "ANA"}), "Bank Account"),
            "Cuenta Expansion"
        );
        assert_eq!(
            account_name(&json!({"name": "Cuenta Nómina"}), "Bank Account"),
            "Cuenta Nómina"
        );
        assert_eq!(
            account_name(
                &json!({"product": " ", "account_id": {"iban": "ES12 3456"}}),
                "Bank Account"
            ),
            "ES12 3456"
        );
        assert_eq!(account_name(&json!({}), "Bank Account"), "Bank Account");
    }
}
