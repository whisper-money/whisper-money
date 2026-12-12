//! `App\Services\Forecast\ForecastMatchRules`: the recognition rules (JsonLogic, as automation
//! rules store them) a forecast line is created with.

use serde_json::{Value, json};

/// The rule a line named `name` gets: a payment whose description contains the name, in lower
/// case; none for a blank name (`forName()`).
#[must_use]
pub fn for_name(name: &str) -> Option<Value> {
    let needle = name.trim().to_lowercase();

    (!needle.is_empty()).then(|| json!({ "in": [needle, { "var": "description" }] }))
}

/// The rule for lines made of the charges with these fingerprints: every word of one in the
/// charge's `field`, any of several for a line made of several payments; none when a fingerprint
/// is missing (`forFingerprints()`).
#[must_use]
pub fn for_fingerprints(sources: &[(Option<&str>, &str)]) -> Option<Value> {
    let mut rules = Vec::with_capacity(sources.len());
    for (fingerprint, field) in sources {
        let fingerprint = fingerprint.filter(|fingerprint| !fingerprint.is_empty())?;
        let mut words: Vec<&str> = Vec::new();
        for word in fingerprint.split(' ') {
            if !words.contains(&word) {
                words.push(word);
            }
        }
        let conditions: Vec<Value> = words
            .into_iter()
            .map(|word| json!({ "in": [word, { "var": field }] }))
            .collect();
        rules.push(json!({ "and": conditions }));
    }

    match rules.len() {
        0 => None,
        1 => rules.pop(),
        _ => Some(json!({ "or": rules })),
    }
}
