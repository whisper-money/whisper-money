//! The two locales a request has, as the PHP app keeps them apart: the language the app is
//! translated into (`App\Enums\Locale`, two letters, `lang/<language>.json`), and the region
//! amounts and dates are written in (`App\Services\FormatLocaleOptions`, such as `es-MX`).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use serde_json::{Map, Value};

use crate::rules::php_float_cast;

/// The languages the app is translated into, as `App\Enums\Locale` lists them.
// @parity enum:App\Enums\Locale
pub const LANGUAGES: &[&str] = &["en", "es", "fr"];

/// The language nothing else names: `app.locale` and `app.fallback_locale`.
pub const DEFAULT_LANGUAGE: &str = "en";

/// The regions amounts and dates may be written in: `config/format_locales.php`'s `options`.
// @parity config:format_locales.options
pub const FORMAT_LOCALES: &[&str] = &[
    "ar-KW", "ar-SA", "cs-CZ", "da-DK", "de-CH", "de-DE", "en-AU", "en-CA", "en-GB", "en-GH", "en-IE", "en-IN",
    "en-NG", "en-NZ", "en-PK", "en-SG", "en-US", "es-419", "es-AR", "es-BO", "es-CL", "es-CO", "es-DO", "es-ES",
    "es-GT", "es-HN", "es-MX", "es-PE", "es-PY", "es-UY", "es-VE", "fr-CA", "fr-FR", "it-IT", "ja-JP", "nl-NL",
    "pt-BR", "pt-PT", "sr-RS", "sv-SE", "th-TH", "zh-CN", "zh-HK",
];

/// Whether the app is translated into `language`.
pub fn is_language(language: &str) -> bool {
    LANGUAGES.contains(&language)
}

/// The language an `Accept-Language` header asks for, as `Locale::detectFromHeader()` reads it:
/// only the header's first tag counts, and anything but Spanish or French is English.
pub fn language_from_header(accept_language: Option<&str>) -> &'static str {
    let header = accept_language.unwrap_or_default();

    ["es", "fr"]
        .into_iter()
        .find(|language| {
            header == *language
                || header
                    .get(..2)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(language))
                    && matches!(header.as_bytes().get(2), Some(b'-' | b',' | b';'))
        })
        .unwrap_or(DEFAULT_LANGUAGE)
}

/// The region a browser asks for, or the language's own default when it names none the app
/// offers: `FormatLocaleOptions::detectFromHeader()`.
pub fn format_locale_from_header(accept_language: Option<&str>, language: Option<&str>) -> String {
    requested_format_locale(accept_language).map_or_else(|| fallback_format_locale(language).to_owned(), str::to_owned)
}

/// What a language formatted like before regions existed: `FormatLocaleOptions::fallbackFor()`.
// @parity config:format_locales.fallbacks
// @parity config:format_locales.default
pub fn fallback_format_locale(language: Option<&str>) -> &'static str {
    match language.and_then(|language| language.get(..2)) {
        Some("es") => "es-ES",
        Some("fr") => "fr-FR",
        _ => "en-US",
    }
}

/// The first tag the header lists, in its order of preference, that the app offers:
/// `FormatLocaleOptions::requestedInHeader()`.
pub fn requested_format_locale(accept_language: Option<&str>) -> Option<&'static str> {
    preferred_tags(accept_language.unwrap_or_default())
        .into_iter()
        .find_map(|tag| {
            let tag = tag.replace('_', "-");

            FORMAT_LOCALES
                .iter()
                .find(|code| code.eq_ignore_ascii_case(&tag))
                .copied()
        })
}

/// The header's tags sorted by quality, highest first, keeping their order on ties: the keys of
/// Symfony's `AcceptHeader::all()`. Its quality is PHP's `(float)` of the last `q` (`q=abc` is 0);
/// a tag with any other parameter (`es-GT;level=1`) keeps it in its key and names no region, and a
/// repeated tag takes the place and quality of its last copy. Quoted values aren't read.
fn preferred_tags(header: &str) -> Vec<&str> {
    let mut tags: Vec<(&str, f64)> = Vec::new();

    for item in header.split(',') {
        let mut parts = item.split(';').map(str::trim).filter(|part| !part.is_empty());
        let Some(tag) = parts.next().and_then(|tag| tag.split('=').next()).map(str::trim) else {
            continue;
        };
        let mut quality = 1.0;
        let mut has_other_parameters = false;
        for parameter in parts {
            let (name, value) = parameter
                .split_once('=')
                .map_or((parameter, None), |(name, value)| (name.trim(), Some(value.trim())));
            if name.eq_ignore_ascii_case("q") {
                quality = value.map_or(1.0, php_float_cast);
            } else {
                has_other_parameters = true;
            }
        }
        if has_other_parameters || tag.is_empty() {
            continue;
        }

        // A repeated tag moves to its last copy, so the list stays in the order PHP ties on.
        tags.retain(|(seen, _)| *seen != tag);
        tags.push((tag, quality));
    }

    // PHP's `<=>`: -0 and 0 tie. `php_float_cast` never gives NaN.
    tags.sort_by(|(_, first), (_, second)| second.partial_cmp(first).unwrap_or(Ordering::Equal));

    tags.into_iter().map(|(tag, _)| tag).collect()
}

/// `lang/<language>/auth.php`'s `failed` line, which Fortify gives a refused login with
/// `trans('auth.failed')`. The PHP files aren't JSON, so the lines are copied here.
pub fn failed_login_message(language: &str) -> &'static str {
    match language {
        "es" => "Estas credenciales no coinciden con nuestros registros.",
        "fr" => "Aucun compte enregistré avec les identifiants fournis.",
        _ => "These credentials do not match our records.",
    }
}

/// `lang/<language>/pagination.php`'s `previous` or `next` line, the labels a paginator's first
/// and last links carry. Copied here, as [`failed_login_message`]'s.
pub fn pagination_line(key: &str, language: &str) -> &'static str {
    match (language, key) {
        ("es", "previous") => "&laquo; Anterior",
        ("es", _) => "Siguiente &raquo;",
        ("fr", "previous") => "&laquo; précèdent",
        ("fr", _) => "Suivant &raquo;",
        (_, "previous") => "&laquo; Previous",
        _ => "Next &raquo;",
    }
}

/// `lang/<language>/passwords.php`'s line for one of the password broker's statuses (`sent`,
/// `reset`, `throttled`, `token`, `user`), which Fortify answers with `trans($status)`. Copied
/// here, as [`failed_login_message`]'s.
pub fn password_broker_line(key: &str, language: &str) -> &'static str {
    match (language, key) {
        ("es", "reset") => "Tu contraseña ha sido restablecida.",
        ("es", "sent") => "Te hemos enviado por correo electrónico el enlace para restablecer tu contraseña.",
        ("es", "throttled") => "Por favor espera antes de intentar de nuevo.",
        ("es", "token") => "Este token de restablecimiento de contraseña es inválido.",
        ("es", _) => "No podemos encontrar un usuario con esa dirección de correo electrónico.",
        ("fr", "reset") => "Votre mot de passe a été réinitialisé.",
        ("fr", "sent") => "Nous vous avons envoyé par e-mail le lien de réinitialisation de votre mot de passe.",
        ("fr", "throttled") => "Veuillez patienter avant de réessayer.",
        ("fr", "token") => "Ce jeton de réinitialisation de mot de passe n'est pas valide.",
        ("fr", _) => "Aucun utilisateur ne correspond à cette adresse e-mail.",
        (_, "reset") => "Your password has been reset.",
        (_, "sent") => "We have emailed your password reset link.",
        (_, "throttled") => "Please wait before retrying.",
        (_, "token") => "This password reset token is invalid.",
        _ => "We can't find a user with that email address.",
    }
}

/// A translation file's lines, flat, keyed as written.
type Lines = Arc<Map<String, Value>>;

/// One language's `lang/<language>.json`, as the translator reads it, with English underneath
/// as `app.fallback_locale`.
#[derive(Clone)]
pub struct Translations {
    lines: Lines,
    fallback: Lines,
}

impl Translations {
    /// The translations of `language`, read once per change to its file.
    pub fn of(language: &str) -> Self {
        Self {
            lines: TranslationFile::of(language).lines(),
            fallback: TranslationFile::of(DEFAULT_LANGUAGE).lines(),
        }
    }

    /// The line for `key`, as `__($key)` translates it: the language's own, else English's,
    /// else the key itself.
    pub fn get(&self, key: &str) -> String {
        self.lines
            .get(key)
            .or_else(|| self.fallback.get(key))
            .and_then(Value::as_str)
            .unwrap_or(key)
            .to_owned()
    }

    /// `__($key, $replace)`: the line with each `:name` replaced, and `:Name` and `:NAME` by the
    /// value capitalised and upper-cased, as Laravel's `makeReplacements()` does with `strtr`.
    pub fn line_with(&self, key: &str, replace: &[(&str, &str)]) -> String {
        strtr(&self.get(key), &replacements(replace))
    }

    /// `trans_choice($key, $number, $replace)`: a line of forms led by an interval, `{n}` or
    /// `[from,to]` (`*` for no upper bound), gives the first form whose interval holds `number`.
    /// Otherwise (no interval, or none that holds) it is a two-form line (`one|many`): the first
    /// form for exactly one, the second otherwise. `:count` is the bare number unless `replace`
    /// names it. Not for zero in a plain two-form line: French, where Laravel reads 0 as singular,
    /// would come out plural.
    pub fn choice(&self, key: &str, number: i64, replace: &[(&str, &str)]) -> String {
        let line = self.get(key);
        let mut forms = line.split('|').map(|form| {
            form.split_once('}')
                .or_else(|| form.split_once(']'))
                .map_or(form, |(_, text)| text)
        });
        let one = forms.next().unwrap_or_default();
        // `MessageSelector::choose()` trims the form an interval picks, and only that one.
        let by_interval = line
            .split('|')
            .find_map(|form| interval_form(form, number))
            .map(str::trim);
        let form = by_interval.unwrap_or(if number == 1 { one } else { forms.next().unwrap_or(one) });

        let count = number.to_string();
        let mut replace = replace.to_vec();
        if !replace.iter().any(|(name, _)| *name == "count") {
            replace.push(("count", &count));
        }
        strtr(form, &replacements(&replace))
    }
}

/// Each `:name` with its value, and `:Name` and `:NAME` with it capitalised and upper-cased.
fn replacements(replace: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::with_capacity(replace.len() * 3);
    for (name, value) in replace {
        pairs.push((format!(":{}", ucfirst(name)), ucfirst(value)));
        pairs.push((format!(":{}", name.to_uppercase()), value.to_uppercase()));
        pairs.push((format!(":{name}"), (*value).to_owned()));
    }

    pairs
}

/// A language's translation file and when it last changed.
pub struct TranslationFile {
    pub language: String,
    /// Seconds since the epoch, `0` when the file doesn't exist: PHP's `filemtime()`.
    pub modified_at: u64,
    path: PathBuf,
}

impl TranslationFile {
    pub fn of(language: &str) -> Self {
        let path = laravel::config().app.base_path.join(format!("lang/{language}.json"));
        let modified_at = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_secs());

        Self {
            language: language.to_owned(),
            modified_at,
            path,
        }
    }

    /// Every line of the file, flat, keyed as written. Decoded once for each version of the file:
    /// the Spanish one runs to hundreds of kilobytes.
    pub fn lines(&self) -> Lines {
        static DECODED: OnceLock<Mutex<HashMap<(String, u64), Lines>>> = OnceLock::new();

        let key = (self.language.clone(), self.modified_at);
        let mut decoded = DECODED
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        Arc::clone(decoded.entry(key).or_insert_with(|| {
            let lines = std::fs::read_to_string(&self.path)
                .ok()
                .and_then(|contents| serde_json::from_str(&contents).ok())
                .unwrap_or_default();

            Arc::new(lines)
        }))
    }
}

/// `Str::ucfirst()`.
pub fn ucfirst(value: &str) -> String {
    let mut characters = value.chars();
    characters
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().chain(characters).collect())
}

/// PHP's `strtr($subject, $pairs)`: the longest key wins at each position, later pairs win over
/// earlier ones with the same key, and what was put in is never searched again.
fn strtr(subject: &str, pairs: &[(String, String)]) -> String {
    let mut by_key: Vec<(&str, &str)> = Vec::new();
    for (key, value) in pairs {
        if key.is_empty() {
            continue;
        }
        match by_key.iter_mut().find(|(existing, _)| existing == key) {
            Some(entry) => entry.1 = value,
            None => by_key.push((key, value)),
        }
    }
    by_key.sort_by_key(|(key, _)| std::cmp::Reverse(key.len()));

    let mut out = String::with_capacity(subject.len());
    let mut rest = subject;
    'scan: while !rest.is_empty() {
        for (key, value) in &by_key {
            if let Some(after) = rest.strip_prefix(key) {
                out.push_str(value);
                rest = after;
                continue 'scan;
            }
        }
        let mut characters = rest.chars();
        if let Some(character) = characters.next() {
            out.push(character);
        }
        rest = characters.as_str();
    }

    out
}

/// `__($key)` in the request's language.
#[must_use]
pub fn translate(key: &str) -> String {
    Translations::of(&crate::http::middleware::current_language()).get(key)
}

/// The text of a form led by an interval that holds `number`.
fn interval_form(form: &str, number: i64) -> Option<&str> {
    let (selector, text) = form.split_once(['}', ']']).filter(|_| form.starts_with(['{', '[']))?;
    let selector = &selector[1..];
    let holds = if form.starts_with('{') {
        selector.parse::<i64>().is_ok_and(|exact| exact == number)
    } else {
        selector.split_once(',').is_some_and(|(from, to)| {
            from.trim().parse::<i64>().is_ok_and(|from| number >= from)
                && (to.trim() == "*" || to.trim().parse::<i64>().is_ok_and(|to| number <= to))
        })
    };

    holds.then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacements_follow_laravels_make_replacements() {
        let pairs = |items: &[(&str, &str)]| -> Vec<(String, String)> {
            items
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect()
        };

        assert_eq!(
            strtr(":count of :counter", &pairs(&[(":count", "3"), (":counter", "9")])),
            "3 of 9"
        );
        assert_eq!(strtr(":a", &pairs(&[(":a", ":b"), (":b", "x")])), ":b");
        assert_eq!(ucfirst("élan"), "Élan");
    }

    #[test]
    fn the_failed_login_message_is_the_php_translation() {
        for language in LANGUAGES {
            let path = format!("{}/../lang/{language}/auth.php", env!("CARGO_MANIFEST_DIR"));
            let translations = std::fs::read_to_string(&path).unwrap();
            let line = format!("'failed' => '{}'", failed_login_message(language).replace('\'', "\\'"));

            assert!(translations.contains(&line), "{path} has no {line}");
        }
    }

    #[test]
    fn the_pagination_lines_are_the_php_translations() {
        for language in LANGUAGES {
            let path = format!("{}/../lang/{language}/pagination.php", env!("CARGO_MANIFEST_DIR"));
            let translations = std::fs::read_to_string(&path).unwrap();

            for key in ["previous", "next"] {
                let line = format!("'{key}' => '{}'", pagination_line(key, language));
                assert!(translations.contains(&line), "{path} has no {line}");
            }
        }
    }

    #[test]
    fn the_password_broker_lines_are_the_php_translations() {
        for language in LANGUAGES {
            let path = format!("{}/../lang/{language}/passwords.php", env!("CARGO_MANIFEST_DIR"));
            let translations = std::fs::read_to_string(&path).unwrap();

            for key in ["reset", "sent", "throttled", "token", "user"] {
                let line = password_broker_line(key, language);
                let php_line = [
                    format!("'{key}' => '{}'", line.replace('\'', "\\'")),
                    format!("'{key}' => \"{line}\""),
                ];

                assert!(
                    php_line.iter().any(|php_line| translations.contains(php_line)),
                    "{path} has no {key} line {line}"
                );
            }
        }
    }

    #[test]
    fn the_language_comes_from_the_first_tag_of_the_header() {
        for (header, expected) in [
            (Some("es-ES,es;q=0.9"), "es"),
            (Some("es"), "es"),
            (Some("fr-FR,fr;q=0.9,en;q=0.8"), "fr"),
            (Some("fr"), "fr"),
            (Some("FR-ca"), "fr"),
            (Some("en-US,en;q=0.9"), "en"),
            (Some("de-DE,de;q=0.9"), "en"),
            (Some("esperanto"), "en"),
            (Some(""), "en"),
            (None, "en"),
        ] {
            assert_eq!(language_from_header(header), expected, "{header:?}");
        }
    }

    #[test]
    fn a_signed_out_visitor_gets_the_region_their_browser_asks_for() {
        assert_eq!(format_locale_from_header(Some("es-CO,es;q=0.9"), Some("es")), "es-CO");
    }

    #[test]
    fn every_region_is_offered_once() {
        let mut codes = FORMAT_LOCALES.to_vec();
        codes.sort_unstable();
        codes.dedup();

        assert_eq!(codes.len(), FORMAT_LOCALES.len());
    }

    #[test]
    fn the_region_is_the_first_offered_tag_by_quality() {
        assert_eq!(format_locale_from_header(Some("es-MX,es;q=0.9"), Some("es")), "es-MX");
        assert_eq!(
            format_locale_from_header(Some("de-AT,es-ar;q=0.5,fr-FR;q=0.8"), None),
            "fr-FR"
        );
        assert_eq!(format_locale_from_header(Some("es_mx"), None), "es-MX");
        assert_eq!(format_locale_from_header(Some("de-AT"), Some("es")), "es-ES");
        assert_eq!(format_locale_from_header(None, Some("fr")), "fr-FR");
        assert_eq!(format_locale_from_header(None, None), "en-US");
    }
}
