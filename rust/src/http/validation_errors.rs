//! Laravel's own validation messages in the reader's language, from the `lang/<language>/validation.php`
//! the PHP app reads.
//!
//! The rules word their refusals in English, the framework's as much as the app's own, and a refusal
//! is translated once, as it is rendered: the English template it was written from is its key, as an
//! English text is the key of `__()`. A text that no template gives (a PHP `messages()` of its own, or
//! one `translate()` already put in the reader's language) is left as it is.
//!
//! Only the `web` group has a language, as in PHP: `/api/v1` and the MCP server answer in English.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use laravel::errors::Errors;
use laravel::http::Redirect;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use regex::{Captures, Regex};
use serde_json::json;

use crate::http::middleware::current_language;
use crate::locale::{DEFAULT_LANGUAGE, LanguageLines, language_lines};

/// Renders validation errors as the framework does, translated, but for the old input of a page visit:
/// the framework keeps the body a handler read to itself, and React keeps what the reader typed. The
/// one handler whose page reads it, `confirmed_two_factor_authentication`, flashes it itself.
pub fn register(errors: &mut Errors) {
    errors.render(|invalid: &InvalidInput, request, status| {
        let language = current_language();
        if language == DEFAULT_LANGUAGE || status != StatusCode::UNPROCESSABLE_ENTITY {
            return None;
        }

        let invalid = translated(invalid, &language);
        if request.expects_json() {
            let body = json!({ "message": invalid.to_string(), "errors": invalid });

            return Some((status, Json(body)).into_response());
        }
        request.session().ok()?;

        Some(Redirect::back().with_errors(invalid).into_response())
    });
}

/// The same errors, each in `language` when Laravel has a line for it.
#[must_use]
pub fn translated(invalid: &InvalidInput, language: &str) -> InvalidInput {
    if language == DEFAULT_LANGUAGE {
        return invalid.clone();
    }

    let lines = language_lines(language, "validation");
    let mut errors = InvalidInput::new();
    for (field, messages) in invalid.errors() {
        for message in messages {
            errors.add(
                field,
                translated_message(message, &lines).unwrap_or_else(|| message.clone()),
            );
        }
    }

    match invalid.form() {
        "default" => errors,
        form => errors.for_form(form),
    }
}

/// One of `lang/en/validation.php`'s lines, as the pattern of the messages it gives.
struct Template {
    key: String,
    pattern: Regex,
    /// How much of it isn't a placeholder: "… is required when :other is :value." also fits what
    /// "… is required." gives, and the longer one is meant.
    fixed_length: usize,
}

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(":([a-z]+)").expect("a valid pattern"));

/// The English templates, the most specific first.
fn templates() -> Arc<Vec<Template>> {
    static READ: Mutex<Option<Arc<Vec<Template>>>> = Mutex::new(None);

    let mut read = READ.lock().unwrap_or_else(PoisonError::into_inner);

    Arc::clone(read.get_or_insert_with(|| {
        let mut templates: Vec<Template> = language_lines(DEFAULT_LANGUAGE, "validation")
            .iter()
            .filter(|(key, _)| !key.starts_with("custom.") && !key.starts_with("attributes."))
            .map(|(key, line)| template(key, line))
            .collect();
        templates.sort_by(|one, other| (other.fixed_length, &one.key).cmp(&(one.fixed_length, &other.key)));

        Arc::new(templates)
    }))
}

fn template(key: &str, line: &str) -> Template {
    let mut pattern = String::from("(?s)^");
    let mut named: Vec<&str> = Vec::new();
    let mut fixed_length = 0;
    let mut end = 0;
    for placeholder in PLACEHOLDER.captures_iter(line) {
        let (whole, [name]) = placeholder.extract();
        let start = placeholder.get(0).map_or(end, |found| found.start());
        pattern.push_str(&regex::escape(&line[end..start]));
        fixed_length += start - end;
        end = start + whole.len();
        // A pattern may name a group once: `:attribute` comes twice in `password.uncompromised`.
        let value = match name {
            _ if named.contains(&name) => ".+?".to_owned(),
            // A size is a number, or "must be :size." would fit "must be anything."
            "min" | "max" | "size" | "digits" => format!(r"(?<{name}>-?[\d.,]+)"),
            _ => format!("(?<{name}>.+?)"),
        };
        named.push(name);
        pattern.push_str(&value);
    }
    pattern.push_str(&regex::escape(&line[end..]));
    pattern.push('$');

    Template {
        key: key.to_owned(),
        pattern: Regex::new(&pattern).expect("a valid pattern"),
        fixed_length: fixed_length + line.len() - end,
    }
}

/// The rules whose `:values` are other fields' names, their longer variants included.
const LISTING_FIELDS: [&str; 3] = ["required_with", "present_with", "missing_with"];

/// The app's own refusals that read like one of Laravel's: no language has a line for them, so PHP
/// leaves them in English.
const LEFT_IN_ENGLISH: [&str; 1] = ["The selected parent category is invalid."];

/// The message in the language of `lines`, if one of Laravel's templates gave it.
fn translated_message(message: &str, lines: &LanguageLines) -> Option<String> {
    if LEFT_IN_ENGLISH.contains(&message) {
        return None;
    }

    let templates = templates();
    let (template, values) = templates
        .iter()
        .find_map(|template| Some((template, template.pattern.captures(message)?)))?;
    let line = lines.get(&template.key)?;

    Some(
        PLACEHOLDER
            .replace_all(line, |placeholder: &Captures<'_>| {
                let name = &placeholder[1];
                values.name(name).map_or_else(
                    || placeholder[0].to_owned(),
                    |value| match name {
                        "attribute" | "other" | "date" => attribute(value.as_str(), lines),
                        // These list fields, where `mimes` or `starts_with` list values.
                        "values" if LISTING_FIELDS.iter().any(|rule| template.key.starts_with(rule)) => value
                            .as_str()
                            .split(" / ")
                            .map(|field| attribute(field, lines))
                            .collect::<Vec<_>>()
                            .join(" / "),
                        _ => value.as_str().to_owned(),
                    },
                )
            })
            .into_owned(),
    )
}

/// A field's name as `validation.attributes` gives it, or as it was.
fn attribute(name: &str, lines: &LanguageLines) -> String {
    lines
        .get(&format!("attributes.{}", name.replace(' ', "_")))
        .cloned()
        .unwrap_or_else(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn line(key: &str) -> Template {
        let english: HashMap<&str, &str> = HashMap::from([
            ("size.numeric", "The :attribute field must be :size."),
            (
                "uncompromised",
                "The given :attribute has leaked. Choose a different :attribute.",
            ),
        ]);

        template(key, english[key])
    }

    #[test]
    fn a_size_only_fits_a_number() {
        let size = line("size.numeric");

        assert!(size.pattern.is_match("The rate field must be 2.5."));
        assert!(!size.pattern.is_match("The rate field must be a finite number."));
    }

    #[test]
    fn a_placeholder_may_come_twice() {
        let message = "The given password has leaked. Choose a different password.";

        assert_eq!(
            &line("uncompromised").pattern.captures(message).unwrap()["attribute"],
            "password"
        );
    }
}
