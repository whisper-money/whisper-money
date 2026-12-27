//! `App\Services\Widgets\Gateway\DashboardVariables`: what a data call's parameters may reference
//! as `{{range.from}}`, filled in before the call is made. The dashboard sends its range; without
//! one, it is the user's current month.

use std::sync::LazyLock;

use laravel::time::civil::Date;
use regex::{Captures, Regex};
use serde_json::Value;

/// The variables a parameter may reference.
pub const NAMES: [&str; 2] = ["range.from", "range.to"];

/// PHP's pattern, without `/u`: `\s` is ASCII whitespace.
static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{[ \t\n\x0B\x0C\r]*([^{}]*?)[ \t\n\x0B\x0C\r]*\}\}").expect("a pattern"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DashboardVariables {
    from: Date,
    to: Date,
}

impl DashboardVariables {
    #[must_use]
    pub const fn new(from: Date, to: Date) -> Self {
        Self { from, to }
    }

    /// The month `day` falls in (`forMonthOf()`).
    #[must_use]
    pub fn for_month_of(day: Date) -> Self {
        Self::new(day.first_of_month(), day.last_of_month())
    }

    /// The variable names `value` references, as written (`referencedIn()`).
    #[must_use]
    pub fn referenced_in(value: &str) -> Vec<String> {
        REFERENCE
            .captures_iter(value)
            .map(|reference| reference[1].to_owned())
            .collect()
    }

    /// `value` with every variable it references filled in, through lists and objects; a
    /// reference to no variable is left as written (`fill()`).
    #[must_use]
    pub fn fill(&self, value: &Value) -> Value {
        match value {
            Value::Array(items) => Value::Array(items.iter().map(|item| self.fill(item)).collect()),
            Value::Object(entries) => Value::Object(
                entries
                    .iter()
                    .map(|(key, item)| (key.clone(), self.fill(item)))
                    .collect(),
            ),
            Value::String(text) => Value::String(
                REFERENCE
                    .replace_all(text, |reference: &Captures<'_>| {
                        self.value(&reference[1]).unwrap_or_else(|| reference[0].to_owned())
                    })
                    .into_owned(),
            ),
            other => other.clone(),
        }
    }

    fn value(&self, name: &str) -> Option<String> {
        match name {
            "range.from" => Some(self.from.to_string()),
            "range.to" => Some(self.to.to_string()),
            _ => None,
        }
    }
}
