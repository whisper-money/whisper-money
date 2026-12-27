//! `App\Services\Ai\DescriptionTokenizer`: a bank description as the words that name its
//! counterparty. PHP reads `\s` as ASCII in its patterns without `/u` and as Unicode in those with
//! it (`/u` turns on UCP), and so do these.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

const MIN_TOKEN_LENGTH: usize = 3;

/// Words that only announce what follows (a reference, a mandate, a number).
const REFERENCE_MARKERS: [&str; 15] = [
    "ref",
    "refs",
    "referencia",
    "reference",
    "nref",
    "mandato",
    "mandate",
    "num",
    "numero",
    "número",
    "number",
    "txn",
    "trx",
    "operacion",
    "operación",
];

/// Month names and their usual abbreviations in the languages the app speaks.
const MONTH_NAMES: [&str; 55] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "setiembre",
    "octubre",
    "noviembre",
    "diciembre",
    "january",
    "february",
    "march",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "janvier",
    "février",
    "fevrier",
    "avril",
    "juin",
    "juillet",
    "août",
    "aout",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
    "decembre",
    "ene",
    "feb",
    "abr",
    "sep",
    "sept",
    "oct",
    "nov",
    "dic",
    "jan",
    "apr",
    "jun",
    "jul",
    "aug",
    "dec",
    "fev",
    "avr",
    "jui",
    "aou",
];

static WHITESPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\t\n\x0B\x0C\r ]+").expect("a pattern"));
static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+").expect("a pattern"));
static NOT_LETTERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\s]+").expect("a pattern"));
static NOT_WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").expect("a pattern"));
static WITH_DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S*\d\S*").expect("a pattern"));
static NOISE: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| REFERENCE_MARKERS.into_iter().chain(MONTH_NAMES).collect());

/// A description as lowercased words, digits and punctuation stripped and very short words
/// dropped (`tokens()`).
#[must_use]
pub fn tokens(value: &str) -> Vec<String> {
    let value = normalize(value);
    let value = DIGITS.replace_all(&value, " ");
    let value = NOT_LETTERS.replace_all(&value, " ");
    let value = normalize(&value);
    if value.is_empty() {
        return Vec::new();
    }

    value
        .split(' ')
        .filter(|token| token.chars().count() >= MIN_TOKEN_LENGTH)
        .map(str::to_owned)
        .collect()
}

/// The words that stay the same from one charge of a counterparty to the next, in their order: a
/// word carrying a digit goes whole, and so do reference markers and month names
/// (`stableTokens()`).
#[must_use]
pub fn stable_tokens(value: &str) -> Vec<String> {
    let value = NOT_WORDS.replace_all(&value.to_lowercase(), " ").into_owned();
    let value = WITH_DIGIT.replace_all(&value, " ");

    tokens(&value)
        .into_iter()
        .filter(|token| !NOISE.contains(token.as_str()))
        .collect()
}

/// In how many descriptions each token appears, once per description: `documentFrequency()`.
#[must_use]
pub fn document_frequency<'a>(descriptions: impl IntoIterator<Item = &'a str>) -> HashMap<String, usize> {
    let mut frequency = HashMap::new();
    for description in descriptions {
        let mut seen = HashSet::new();
        for token in tokens(description) {
            if seen.insert(token.clone()) {
                *frequency.entry(token).or_insert(0) += 1;
            }
        }
    }
    frequency
}

/// The tokens of a description found in no more than `noise_threshold` descriptions of the corpus,
/// deduplicated and sorted; all of its tokens when every one is that common:
/// `distinctiveTokens()`.
#[must_use]
pub fn distinctive_tokens(value: &str, frequency: &HashMap<String, usize>, noise_threshold: f64) -> Vec<String> {
    let all_tokens = tokens(value);
    #[allow(clippy::cast_precision_loss)]
    let mut distinctive: Vec<String> = all_tokens
        .iter()
        .filter(|token| frequency.get(*token).copied().unwrap_or(0) as f64 <= noise_threshold)
        .cloned()
        .collect();
    if distinctive.is_empty() {
        distinctive = all_tokens;
    }
    distinctive.sort();
    distinctive.dedup();
    distinctive
}

/// Lowercased, ASCII whitespace runs collapsed to one space and trimmed:
/// `trim(preg_replace('/\s+/', ' ', mb_strtolower($value)))`.
#[must_use]
pub fn normalize(value: &str) -> String {
    WHITESPACE
        .replace_all(&value.to_lowercase(), " ")
        .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
        .to_owned()
}
