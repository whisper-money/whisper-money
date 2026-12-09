//! `App\Enums\AccountType` and `App\Enums\BankingProvider`, ported from `tests/Unit/Enums`.

use std::collections::HashMap;

use app::enums::AccountType::{self, *};
use app::enums::BankingProvider;

/// Asserts `predicate` holds for exactly the `expected` types, as the PHP datasets list them.
fn assert_exactly(predicate: fn(AccountType) -> bool, expected: &[AccountType]) {
    for kind in AccountType::ALL {
        assert_eq!(predicate(kind), expected.contains(&kind), "{kind:?}");
    }
}

#[test]
fn account_types_support_an_invested_amount_only_on_investment_retirement_and_savings() {
    assert_exactly(
        AccountType::supports_invested_amount,
        &[Investment, Retirement, Savings],
    );
}

#[test]
fn account_types_set_money_aside_only_on_savings_investment_and_retirement() {
    assert_exactly(AccountType::is_set_aside, &[Savings, Investment, Retirement]);
}

#[test]
fn account_types_reduce_net_worth_only_for_loans() {
    assert_exactly(AccountType::reduces_net_worth, &[Loan]);
}

#[test]
fn account_types_count_in_net_worth_except_credit_cards() {
    assert_exactly(
        AccountType::counts_in_net_worth,
        &[Checking, Savings, Investment, Retirement, RealEstate, Loan, Others],
    );
}

#[test]
fn account_types_are_non_transactional_only_when_balance_only() {
    assert_exactly(AccountType::is_non_transactional, &[Investment, Retirement, RealEstate]);
}

#[test]
fn banking_providers_use_an_api_key_except_enable_banking() {
    for provider in BankingProvider::ALL {
        assert_eq!(
            provider.uses_api_key(),
            provider != BankingProvider::EnableBanking,
            "{provider:?}"
        );
    }
}

#[test]
fn banking_providers_default_investment_providers_to_investment_and_cash_ones_to_checking() {
    for provider in BankingProvider::ALL {
        let expected = match provider {
            BankingProvider::Wise | BankingProvider::EnableBanking => Checking,
            _ => Investment,
        };
        assert_eq!(provider.default_account_type(), expected, "{provider:?}");
    }
}

#[test]
fn banking_providers_map_credential_inputs_onto_the_encrypted_columns() {
    let input = |pairs: &[(&'static str, &str)]| -> HashMap<&'static str, String> {
        pairs.iter().map(|&(key, value)| (key, value.to_owned())).collect()
    };

    let binance = input(&[("api_key", "key"), ("api_secret", "secret"), ("country", "ES")]);
    assert_eq!(
        BankingProvider::Binance.credential_columns(&binance),
        [("api_token", "key"), ("api_secret", "secret")]
    );

    let interactive_brokers = input(&[("token", "flex-token"), ("query_id", "123456")]);
    assert_eq!(
        BankingProvider::InteractiveBrokers.credential_columns(&interactive_brokers),
        [("api_token", "flex-token"), ("api_secret", "123456")]
    );

    let kraken = input(&[("api_key", "key"), ("api_secret", "secret"), ("country", "ES")]);
    assert_eq!(
        BankingProvider::Kraken.credential_columns(&kraken),
        [("api_token", "key"), ("api_secret", "secret")]
    );

    assert!(
        BankingProvider::EnableBanking
            .credential_columns(&input(&[]))
            .is_empty()
    );
}

#[test]
fn banking_providers_define_credential_fields_for_every_api_key_provider() {
    for provider in BankingProvider::ALL
        .into_iter()
        .filter(|provider| provider.uses_api_key())
    {
        assert!(!provider.credential_fields().is_empty(), "{provider:?}");
    }
}

#[test]
fn banking_providers_know_the_beta_banks() {
    assert!(BankingProvider::EnableBanking.is_beta_bank("Trade Republic", Some("FR")));
    assert!(BankingProvider::EnableBanking.is_beta_bank("DKB", Some("DE")));
    assert!(!BankingProvider::EnableBanking.is_beta_bank("DKB", Some("ES")));
    assert!(!BankingProvider::EnableBanking.is_beta_bank("Santander", Some("ES")));
    assert!(BankingProvider::Kraken.is_beta_bank("Kraken", None));
    assert!(!BankingProvider::Binance.is_beta_bank("Binance", Some("ES")));
}

#[test]
fn account_types_with_a_ledger_are_the_ones_that_keep_one() {
    let keeping_one: Vec<AccountType> = AccountType::ALL
        .into_iter()
        .filter(|kind| kind.has_transaction_ledger())
        .collect();

    assert_eq!(AccountType::WITH_TRANSACTION_LEDGER.to_vec(), keeping_one);
}
