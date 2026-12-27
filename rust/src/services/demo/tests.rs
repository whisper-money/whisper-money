//! The datasets and the generated transactions against PHP's, from
//! `tests/fixtures/demo-transactions-by-php.json`.

use laravel::time::civil::DateTime;
use serde::Deserialize;
use serde_json::{Map, Value};

use super::Dataset;
use super::transactions::transactions;
use crate::support::php_random::MtRand;
use crate::support::sha256;

#[derive(Deserialize)]
struct Fixture {
    datasets: Map<String, Value>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    seed: u32,
    now: String,
    dataset: String,
    next_draw: i64,
    count: usize,
    sha256: String,
    first: Vec<String>,
    last: Vec<String>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("../../../tests/fixtures/demo-transactions-by-php.json"))
        .expect("the fixture parses")
}

fn dataset(name: &str) -> Dataset {
    match name {
        "demo" => Dataset::demo(),
        "review" => Dataset::review(),
        "press" => Dataset::press(),
        other => panic!("no dataset {other}"),
    }
}

#[test]
fn every_dataset_is_the_one_php_seeds_from() {
    for (name, php) in fixture().datasets {
        let mut php = php;
        let rust = serde_json::to_value(dataset(&name)).expect("a dataset serializes");
        if let (Some(rust), Some(php)) = (rust.as_object(), php.as_object_mut()) {
            for (key, value) in php.iter() {
                assert_eq!(rust.get(key), Some(value), "{name}.{key}");
            }
            assert_eq!(rust.len(), php.len(), "{name} has the same keys");
        }
    }
}

#[test]
fn the_transactions_are_the_ones_php_draws_from_the_same_seed() {
    for (index, case) in fixture().cases.iter().enumerate() {
        let now: DateTime = case.now.replace(' ', "T").parse().expect("the case has a time");
        let mut random = MtRand::seeded(case.seed);
        let lines: Vec<String> = transactions(&dataset(&case.dataset).transaction_templates, now, &mut random)
            .into_iter()
            .map(|transaction| {
                format!(
                    "{}|{}|{}|{}|{}\n",
                    transaction.description,
                    transaction.transaction_date,
                    transaction.amount,
                    transaction.category_name,
                    transaction.account_name.unwrap_or_default(),
                )
            })
            .collect();

        let context = format!("case {index} ({} on {})", case.dataset, case.now);
        assert_eq!(lines[..5.min(lines.len())], case.first[..], "{context}: the newest");
        assert_eq!(
            lines[lines.len().saturating_sub(5)..],
            case.last[..],
            "{context}: the oldest"
        );
        assert_eq!(lines.len(), case.count, "{context}: how many");
        assert_eq!(sha256(lines.concat()), case.sha256, "{context}: every one");
        assert_eq!(random.mt_rand(), case.next_draw, "{context}: as many draws");
    }
}
