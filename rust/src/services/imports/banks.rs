//! `BankNameMatcher`: the bank behind each account name of another app's file.

use laravel::str::Str;

use crate::models::concerns::SoftDeletes;
use crate::models::{Bank, User};

/// `BankNameMatcher::match`: the bank behind each account name, matching a bank it equals, or
/// one it contains as whole words (longest first), case and accents aside.
pub async fn matches(user: &User, names: &[String]) -> laravel::Result<Vec<(String, Option<Bank>)>> {
    let mut banks: Vec<(String, Bank)> = Bank::query()
        .filter(Bank::available_for(user) & Bank::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|bank| (normalize_name(&bank.name), bank))
        .filter(|(normalized, _)| !normalized.is_empty())
        .collect();
    banks.sort_by_key(|(normalized, _)| std::cmp::Reverse(normalized.chars().count()));

    Ok(names
        .iter()
        .map(|name| {
            let alias = normalize_name(name);
            let found = (!alias.is_empty())
                .then(|| {
                    banks.iter().find(|(normalized, _)| *normalized == alias).or_else(|| {
                        banks.iter().find(|(normalized, _)| {
                            normalized.chars().count() >= 3 && format!(" {alias} ").contains(&format!(" {normalized} "))
                        })
                    })
                })
                .flatten();

            (name.clone(), found.map(|(_, bank)| bank.clone()))
        })
        .collect())
}

/// A bank name as the matcher compares it: lower case, no accents, words of letters and digits
/// separated by single spaces. A name of only symbols or emoji is empty.
#[must_use]
pub fn normalize_name(value: &str) -> String {
    let ascii: String = value
        .chars()
        .map(|char| {
            if char.is_alphanumeric() {
                char.to_string().ascii()
            } else {
                " ".to_owned()
            }
        })
        .collect::<String>()
        .to_lowercase();

    ascii
        .split(|char: char| !char.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_normalizes_bank_names_without_accents_or_symbols() {
        assert_eq!(normalize_name("Caixa Bank Ñ"), "caixa bank n");
        assert_eq!(normalize_name("LÁRES"), "lares");
        assert_eq!(normalize_name("🐷 ✨"), "");
        assert_eq!(normalize_name("  Wise--Personal "), "wise personal");
    }
}
