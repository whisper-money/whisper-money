//! `App\Services\Widgets\Gateway\ManifestValidator`: checks a widget manifest before it is saved:
//! its name, its size among the fixed ones, its frame, that every data call reads a registered
//! endpoint with the parameters it takes and only the dashboard variables that exist, and the
//! state keys it declares. The messages are written for the agent that sent it, to fix and retry.
//!
//! PHP runs it through Laravel's validator, so this follows that validator where a manifest can
//! tell: the order wildcard rules expand in (after every plain one), an implicit rule stopping its
//! attribute, a blank string skipping the others, and an attribute a wildcard gave named as it is.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use super::endpoints::{self, CURSOR_PARAMETERS, Endpoint, ParameterKind};
use super::state::{self, MAX_BYTES, default_of, value_error};
use super::variables::{DashboardVariables, NAMES};
use crate::rules::{self, laravel_size, loosely_equal};

const WIDTHS: [&str; 3] = ["1/3", "1/2", "1/1"];
const HEIGHTS: [&str; 3] = ["m", "l", "a"];
const FRAMES: [&str; 2] = ["card", "none"];
const STATE_TYPES: [&str; 5] = ["string", "number", "boolean", "array", "record"];
const ITEM_TYPES: [&str; 3] = ["string", "number", "boolean"];

/// The most data calls one widget may declare.
const MAX_CALLS: usize = 20;

/// The most state keys one widget may declare.
pub const MAX_STATE_KEYS: usize = 20;

/// Identifiers a widget cannot destructure from `useWidgetData()`, or that would reach an
/// object's prototype.
const RESERVED_KEYS: [&str; 15] = [
    "__proto__",
    "constructor",
    "prototype",
    "default",
    "class",
    "function",
    "const",
    "let",
    "var",
    "new",
    "delete",
    "this",
    "return",
    "import",
    "export",
];

// PHP's patterns, without `/u`: `$` also matches before a final newline, and `\s` is ASCII
// whitespace.
static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_$][A-Za-z0-9_$]*\n?$").expect("a pattern"));
static ENDPOINT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z]+) (/[^ \t\n\x0B\x0C\r]*)\n?$").expect("a pattern"));

/// Every reason a manifest is refused, by field, in the order Laravel's `MessageBag` keeps them.
pub type ManifestErrors = Vec<(String, Vec<String>)>;

/// The manifest once valid, as `validate()` hands it back: only its `name`, `size`, `frame`,
/// `data` and `state`, in that order.
///
/// # Errors
///
/// Every reason it is not, by field.
pub fn validate(manifest: &Value) -> Result<Value, ManifestErrors> {
    let mut errors = Errors::default();
    for attribute in rules_for(manifest) {
        validate_attribute(manifest, &attribute, &mut errors);
    }

    if errors.is_empty() {
        check_size(manifest, &mut errors);
        if let Some(calls) = manifest.get("data") {
            for (key, call) in items(calls) {
                check_call(&key, call, &mut errors);
            }
        }
        check_state(manifest.get("state"), &mut errors);
    }

    if !errors.is_empty() {
        return Err(errors.0);
    }

    let mut validated = Map::new();
    for key in ["name", "size", "frame", "data", "state"] {
        if let Some(value) = manifest.get(key) {
            validated.insert(key.to_owned(), value.clone());
        }
    }

    Ok(Value::Object(validated))
}

/// One data call, checked as a manifest's would be (`validateCall()`): the params of a lazy call
/// once the widget's overrides are merged over the manifest's, so it reads nothing a manifest
/// could not declare.
///
/// # Errors
///
/// Every reason it can't be made, by field.
pub fn validate_call(key: &str, call: &Value) -> Result<(), ManifestErrors> {
    let mut errors = Errors::default();
    check_call(key, call, &mut errors);

    if errors.is_empty() { Ok(()) } else { Err(errors.0) }
}

#[derive(Default)]
struct Errors(ManifestErrors);

impl Errors {
    fn add(&mut self, field: &str, message: impl Into<String>) {
        match self.0.iter_mut().find(|(known, _)| known == field) {
            Some((_, messages)) => messages.push(message.into()),
            None => self.0.push((field.to_owned(), vec![message.into()])),
        }
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Copy)]
enum Rule {
    Required,
    Sometimes,
    String,
    Array,
    ArrayOf(&'static [&'static str]),
    List,
    Min(usize),
    Max(usize),
    In(&'static [&'static str]),
    Distinct,
    Enum(&'static [&'static str]),
    StrictBoolean,
}

impl Rule {
    const fn name(self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Sometimes => "sometimes",
            Self::String => "string",
            Self::Array | Self::ArrayOf(_) => "array",
            Self::List => "list",
            Self::Min(_) => "min",
            Self::Max(_) => "max",
            Self::In(_) => "in",
            Self::Distinct => "distinct",
            Self::Enum(_) => "enum",
            Self::StrictBoolean => "boolean",
        }
    }
}

/// An attribute with its rules, and whether a wildcard rule gave it, which Laravel names as it is.
type AttributeRules = (String, Vec<Rule>, bool);

/// The rules of `ManifestValidator::validate()`, each wildcard one expanded over the keys the
/// manifest has, after the plain ones, as `ValidationRuleParser` lays them out.
fn rules_for(manifest: &Value) -> Vec<AttributeRules> {
    use Rule::{Array, ArrayOf, Distinct, Enum, In, List, Max, Min, Required, Sometimes, StrictBoolean};

    let plain = vec![
        ("name".to_owned(), vec![Required, Rule::String, Max(80)]),
        (
            "size".to_owned(),
            vec![
                Required,
                ArrayOf(&["width", "height", "allowed_widths", "allowed_heights"]),
            ],
        ),
        ("size.width".to_owned(), vec![Required, In(&WIDTHS)]),
        ("size.height".to_owned(), vec![Required, In(&HEIGHTS)]),
        ("size.allowed_widths".to_owned(), vec![Sometimes, List, Min(1)]),
        ("size.allowed_heights".to_owned(), vec![Sometimes, List, Min(1)]),
        ("frame".to_owned(), vec![Sometimes, Enum(&FRAMES)]),
        ("data".to_owned(), vec![Required, Array, Min(1), Max(MAX_CALLS)]),
        ("state".to_owned(), vec![Sometimes, Array, Max(MAX_STATE_KEYS)]),
    ];
    let mut rules: Vec<AttributeRules> = plain.into_iter().map(|(name, rules)| (name, rules, false)).collect();

    let keys_of = |path: &[&str]| -> Vec<String> {
        lookup(manifest, path)
            .map(|value| items(value).into_iter().map(|(key, _)| key).collect())
            .unwrap_or_default()
    };
    // A rule ending in `*` reaches its keys through `Arr::dot`: the ones it keeps whole (a scalar,
    // an empty array) come first, the arrays it walks into after them.
    let leaves_first = |path: &[&str]| -> Vec<String> {
        let entries = lookup(manifest, path).map(items).unwrap_or_default();
        let (leaves, arrays): (Vec<_>, Vec<_>) = entries.into_iter().partition(|(_, value)| dotted_leaf(value));
        leaves.into_iter().chain(arrays).map(|(key, _)| key).collect()
    };
    for (list, choices) in [("allowed_widths", &WIDTHS), ("allowed_heights", &HEIGHTS)] {
        for key in leaves_first(&["size", list]) {
            rules.push((format!("size.{list}.{key}"), vec![Distinct, In(choices)], true));
        }
    }

    let calls = keys_of(&["data"]);
    let call_rules: [(&str, Vec<Rule>); 5] = [
        ("", vec![ArrayOf(&["endpoint", "params", "paginate", "lazy"])]),
        (".endpoint", vec![Required, Rule::String]),
        (".params", vec![Sometimes, Array]),
        (".paginate", vec![Sometimes, In(&["all"])]),
        (".lazy", vec![Sometimes, StrictBoolean]),
    ];
    for (suffix, call_rule) in call_rules {
        let keys = if suffix.is_empty() {
            leaves_first(&["data"])
        } else {
            calls.clone()
        };
        for key in keys {
            rules.push((format!("data.{key}{suffix}"), call_rule.clone(), true));
        }
    }

    let declarations = keys_of(&["state"]);
    let state_rules: [(&str, Vec<Rule>); 3] = [
        ("", vec![ArrayOf(&["type", "of", "default"])]),
        (".type", vec![Required, In(&STATE_TYPES)]),
        (".of", vec![Sometimes, In(&ITEM_TYPES)]),
    ];
    for (suffix, state_rule) in state_rules {
        let keys = if suffix.is_empty() {
            leaves_first(&["state"])
        } else {
            declarations.clone()
        };
        for key in keys {
            rules.push((format!("state.{key}{suffix}"), state_rule.clone(), true));
        }
    }

    rules
}

fn validate_attribute(manifest: &Value, (attribute, rules, expanded): &AttributeRules, errors: &mut Errors) {
    let path: Vec<&str> = attribute.split('.').collect();
    let value = lookup(manifest, &path);
    if rules.iter().any(|rule| matches!(rule, Rule::Sometimes)) && value.is_none() {
        return;
    }

    for rule in rules {
        let implicit = matches!(rule, Rule::Required);
        let blank = value.and_then(Value::as_str).is_some_and(|text| text.trim().is_empty());
        if !implicit && (blank || value.is_none()) {
            continue;
        }
        if passes(manifest, &path, *rule, value) {
            continue;
        }

        errors.add(attribute, message(attribute, *expanded, rules, *rule));
        if implicit {
            return;
        }
    }
}

fn passes(manifest: &Value, path: &[&str], rule: Rule, value: Option<&Value>) -> bool {
    match rule {
        Rule::Sometimes => true,
        Rule::Required => match value {
            None | Some(Value::Null) => false,
            Some(Value::String(text)) => !text.trim().is_empty(),
            Some(Value::Array(items)) => !items.is_empty(),
            Some(Value::Object(entries)) => !entries.is_empty(),
            Some(_) => true,
        },
        Rule::String => value.is_some_and(Value::is_string),
        Rule::Array => value.is_some_and(is_array),
        Rule::ArrayOf(keys) => value
            .is_some_and(|value| is_array(value) && items(value).iter().all(|(key, _)| keys.contains(&key.as_str()))),
        Rule::List => value.is_some_and(|value| state::array_entries(value).is_some_and(|(is_list, _)| is_list)),
        Rule::Min(min) => value.is_some_and(|value| laravel_size(value) >= min),
        Rule::Max(max) => value.is_some_and(|value| laravel_size(value) <= max),
        Rule::In(choices) | Rule::Enum(choices) => value
            .and_then(Value::as_str)
            .is_some_and(|text| choices.contains(&text)),
        Rule::StrictBoolean => value.is_some_and(Value::is_boolean),
        Rule::Distinct => {
            let Some(value) = value else { return true };
            let siblings = lookup(manifest, &path[..path.len() - 1]).map(items).unwrap_or_default();
            let own = path[path.len() - 1];
            !siblings
                .iter()
                .any(|(key, sibling)| key != own && dotted_leaf(sibling) && loosely_equal(value, sibling))
        }
    }
}

/// Whether `Arr::dot` keeps a value under its own key: anything but a non-empty array.
fn dotted_leaf(value: &Value) -> bool {
    !is_array(value) || items(value).is_empty()
}

fn is_array(value: &Value) -> bool {
    value.is_array() || value.is_object()
}

/// A JSON array or object as PHP's array: its keys, as strings, and values.
fn items(value: &Value) -> Vec<(String, &Value)> {
    state::array_entries(value).map(|(_, items)| items).unwrap_or_default()
}

/// `Arr::get`, by path: `None` when a key is missing or a step is not an array.
fn lookup<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |value, segment| match value {
        Value::Object(entries) => entries.get(*segment),
        Value::Array(list) => segment.parse::<usize>().ok().and_then(|index| list.get(index)),
        _ => None,
    })
}

/// The custom messages `ManifestValidator` gives, by Laravel's key (a `*` stands for one segment).
const CUSTOM_MESSAGES: [(&str, &str); 14] = [
    (
        "size.array",
        "The size takes only width, height, allowed_widths and allowed_heights.",
    ),
    ("size.width.in", "The size.width must be one of: 1/3, 1/2, 1/1."),
    ("size.height.in", "The size.height must be one of: m, l, a."),
    (
        "size.allowed_widths.*.in",
        "Every allowed width must be one of: 1/3, 1/2, 1/1.",
    ),
    (
        "size.allowed_heights.*.in",
        "Every allowed height must be one of: m, l, a.",
    ),
    ("frame.enum", "The frame must be \"card\" (the default) or \"none\"."),
    ("data.max", "A widget can declare at most :max data calls."),
    (
        "data.*.array",
        "Each data call takes only endpoint, params, paginate and lazy.",
    ),
    (
        "data.*.paginate.in",
        "The only paginate value is \"all\", which reads the whole list.",
    ),
    (
        "data.*.lazy.boolean",
        "lazy must be true (the widget loads the call with useLazyWidgetData()) or false.",
    ),
    ("state.max", "A widget can declare at most :max state keys."),
    ("state.*.array", "Each state key takes only type, of and default."),
    (
        "state.*.type.in",
        "A state type must be one of: string, number, boolean, array, record.",
    ),
    (
        "state.*.of.in",
        "A state \"of\" must be one of: string, number, boolean.",
    ),
];

fn custom_message(attribute: &str, rule: &str) -> Option<&'static str> {
    let keys = [format!("{attribute}.{rule}"), rule.to_owned(), attribute.to_owned()];
    keys.iter().find_map(|key| {
        CUSTOM_MESSAGES.iter().find_map(|(source, message)| {
            let source_segments: Vec<&str> = source.split('.').collect();
            let key_segments: Vec<&str> = key.split('.').collect();
            let matches = source_segments.len() == key_segments.len()
                && source_segments
                    .iter()
                    .zip(&key_segments)
                    .all(|(source, key)| *source == "*" || source == key);
            matches.then_some(*message)
        })
    })
}

fn message(attribute: &str, expanded: bool, rules: &[Rule], rule: Rule) -> String {
    let limit = match rule {
        Rule::Min(limit) | Rule::Max(limit) => limit,
        _ => 0,
    };
    if let Some(message) = custom_message(attribute, rule.name()) {
        return message.replace(":max", &limit.to_string());
    }

    let name = if expanded {
        attribute.to_owned()
    } else {
        rules::attribute(attribute)
    };
    let as_array = rules
        .iter()
        .any(|rule| matches!(rule, Rule::Array | Rule::ArrayOf(_) | Rule::List));
    match rule {
        Rule::Required => format!("The {name} field is required."),
        Rule::String => format!("The {name} field must be a string."),
        Rule::Array | Rule::ArrayOf(_) => format!("The {name} field must be an array."),
        Rule::List => format!("The {name} field must be a list."),
        Rule::Min(_) if as_array => format!("The {name} field must have at least {limit} items."),
        Rule::Min(_) => format!("The {name} field must be at least {limit} characters."),
        Rule::Max(_) if as_array => format!("The {name} field must not have more than {limit} items."),
        Rule::Max(_) => format!("The {name} field must not be greater than {limit} characters."),
        Rule::In(_) | Rule::Enum(_) => format!("The selected {name} is invalid."),
        Rule::Distinct => format!("The {name} field has a duplicate value."),
        Rule::StrictBoolean => format!("The {name} field must be true or false."),
        Rule::Sometimes => String::new(),
    }
}

fn check_size(manifest: &Value, errors: &mut Errors) {
    let size = &manifest["size"];
    for (dimension, allowed) in [("width", "allowed_widths"), ("height", "allowed_heights")] {
        let Some(list) = size.get(allowed).filter(|list| !list.is_null()) else {
            continue;
        };
        let own = &size[dimension];
        if !items(list).iter().any(|(_, value)| *value == own) {
            let shown = own.as_str().unwrap_or_default();
            errors.add(
                &format!("size.{allowed}"),
                format!("The size.{allowed} must include the widget's own {dimension}, {shown}."),
            );
        }
    }
}

fn is_identifier(key: &str) -> bool {
    IDENTIFIER.is_match(key) && !RESERVED_KEYS.contains(&key)
}

fn check_call(key: &str, call: &Value, errors: &mut Errors) {
    if !is_identifier(key) {
        errors.add(
            &format!("data.{key}"),
            format!(
                "The data key \"{key}\" must be a JavaScript identifier that is not a reserved word, such as \"spending\": the widget reads it from useWidgetData()."
            ),
        );
    }

    let Some(endpoint) = endpoint(key, call["endpoint"].as_str().unwrap_or_default(), errors) else {
        return;
    };
    let no_params = Value::Array(Vec::new());
    let params = call.get("params").unwrap_or(&no_params);
    let names: Vec<(String, &Value)> = items(params);

    if call.get("paginate").and_then(Value::as_str) == Some("all") {
        check_read_all(key, endpoint, &names, errors);
    }

    for name in endpoint.path_parameters() {
        if !names.iter().any(|(given, _)| given == name) {
            errors.add(
                &format!("data.{key}.params"),
                format!("{} needs params.{name}, the id in its path.", endpoint.name),
            );
        }
    }

    check_params(key, endpoint, &names, errors);
}

fn endpoint(key: &str, name: &str, errors: &mut Errors) -> Option<&'static Endpoint> {
    let field = format!("data.{key}.endpoint");
    let Some(found) = ENDPOINT_NAME.captures(name) else {
        errors.add(
            &field,
            format!("The endpoint \"{name}\" must be a method and a path, such as \"GET /transactions\"."),
        );
        return None;
    };
    if found[1].to_uppercase() != "GET" {
        errors.add(
            &field,
            format!(
                "Widgets only read data: {} is not allowed, only GET endpoints are.",
                &found[1]
            ),
        );
        return None;
    }

    let endpoint = endpoints::find(&format!("GET {}", &found[2]));
    if endpoint.is_none() {
        let names: Vec<&str> = endpoints::ENDPOINTS.iter().map(|endpoint| endpoint.name).collect();
        errors.add(
            &field,
            format!(
                "GET {} is not available to widgets. Use one of: {}.",
                &found[2],
                names.join(", ")
            ),
        );
    }

    endpoint
}

fn check_read_all(key: &str, endpoint: &Endpoint, params: &[(String, &Value)], errors: &mut Errors) {
    if !endpoint.listable {
        errors.add(
            &format!("data.{key}.paginate"),
            format!("{} is not a paginated list, so it takes no paginate.", endpoint.name),
        );
        return;
    }

    for name in CURSOR_PARAMETERS {
        if params.iter().any(|(given, _)| given == name) {
            errors.add(
                &format!("data.{key}.params.{name}"),
                format!("paginate \"all\" reads the whole list, so it takes no {name}."),
            );
        }
    }
}

fn check_params(key: &str, endpoint: &Endpoint, params: &[(String, &Value)], errors: &mut Errors) {
    for (name, value) in params {
        let field = format!("data.{key}.params.{name}");
        let Some(kind) = endpoint.parameter(name) else {
            let takes = if endpoint.parameters.is_empty() {
                "It takes none.".to_owned()
            } else {
                let names: Vec<&str> = endpoint.parameters.iter().map(|(name, _)| *name).collect();
                format!("It takes: {}.", names.join(", "))
            };
            errors.add(
                &field,
                format!("{} has no parameter \"{name}\". {takes}", endpoint.name),
            );
            continue;
        };

        if !has_kind(value, kind) {
            errors.add(
                &field,
                if kind == ParameterKind::List {
                    format!("The {name} parameter must be a list of strings or numbers, or a single string.")
                } else {
                    format!("The {name} parameter must be a string, a number or a boolean.")
                },
            );
            continue;
        }

        check_variables(&field, value, errors);
    }
}

fn has_kind(value: &Value, kind: ParameterKind) -> bool {
    match value {
        Value::String(_) => true,
        Value::Number(_) | Value::Bool(_) => kind == ParameterKind::Value,
        Value::Array(_) | Value::Object(_) => {
            kind == ParameterKind::List
                && state::array_entries(value).is_some_and(|(is_list, items)| {
                    is_list && items.iter().all(|(_, item)| item.is_string() || item.is_number())
                })
        }
        Value::Null => false,
    }
}

/// PHP's `(string)` of a scalar a parameter holds.
fn cast_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(true) => "1".to_owned(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn check_variables(field: &str, value: &Value, errors: &mut Errors) {
    let values: Vec<&Value> = match value {
        Value::Array(_) | Value::Object(_) => items(value).into_iter().map(|(_, item)| item).collect(),
        value => vec![value],
    };
    for item in values {
        for variable in DashboardVariables::referenced_in(&cast_to_string(item)) {
            let variable = variable.as_str();
            if !NAMES.contains(&variable) {
                let known: Vec<String> = NAMES.iter().map(|name| format!("{{{{{name}}}}}")).collect();
                errors.add(
                    field,
                    format!(
                        "{{{{{variable}}}}} is not a dashboard variable. The variables are: {}.",
                        known.join(", ")
                    ),
                );
            }
        }
    }
}

fn check_state(state: Option<&Value>, errors: &mut Errors) {
    let mut defaults = Map::new();
    for (key, declaration) in state.map(items).unwrap_or_default() {
        let field = format!("state.{key}");
        if !is_identifier(&key) {
            errors.add(
                &field,
                format!(
                    "The state key \"{key}\" must be a JavaScript identifier that is not a reserved word, such as \"skippedMonths\"."
                ),
            );
        }

        let kind = declaration["type"].as_str().unwrap_or_default();
        let holds_items = kind == "array" || kind == "record";
        let has_of = declaration.get("of").is_some_and(|of| !of.is_null());
        if holds_items != has_of {
            errors.add(
                &format!("{field}.of"),
                if holds_items {
                    format!(
                        "A state key of type {kind} needs \"of\", the type of its items: one of string, number, boolean."
                    )
                } else {
                    format!("Only array and record state keys take \"of\"; {kind} does not.")
                },
            );
            continue;
        }

        let default = default_of(declaration);
        if let Some(error) = value_error(declaration, &default) {
            errors.add(
                &format!("{field}.default"),
                format!("The default does not fit its type. {error}"),
            );
        }
        defaults.insert(key, default);
    }

    if state::bytes(&defaults) > MAX_BYTES {
        errors.add(
            "state",
            "The state defaults weigh more than 16,384 bytes of JSON together, the most a widget may keep.",
        );
    }
}
