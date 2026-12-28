//! The input of a `/api/v1` write, validated the way the PHP form requests validate it.
//!
//! The API answers a client that may send anything, and its `422` bodies are part of the
//! contract: which fields fail, with which message, in which order, plus a refusal for every field
//! the endpoint doesn't take (`AddsRefusals::unknownFieldRefusals`). Typed input structs can't
//! say "must be a string" for a number or keep Laravel's rule order, so these endpoints read the
//! raw input and check it with [`Validator`], a small port of `Illuminate\Validation\Validator`
//! for the rules they use.

use indexmap::{IndexMap, IndexSet};
use laravel::prelude::*;
use laravel::time::civil::Date;
use laravel::validation::{InvalidInput, Sometimes};
use serde_json::Value;

use crate::locale::translate;
use crate::rules::strict_day;
use crate::support::money::float_text;
use crate::support::date_parsing;

/// The request's input as PHP's `$request->all()` sees it: the body's fields, then the query
/// string's, a body field winning over a query parameter of the same name.
#[derive(Clone)]
pub struct ApiInput {
    fields: IndexMap<String, Value>,
}

impl ApiInput {
    /// The items of a list field, whatever they are keyed by.
    pub fn list(&self, field: &str) -> Vec<&Value> {
        match self.get(field) {
            Some(Value::Array(items)) => items.iter().collect(),
            Some(Value::Object(items)) => items.values().collect(),
            _ => Vec::new(),
        }
    }

    /// Reads the body (JSON or form) and the query string.
    ///
    /// # Errors
    ///
    /// Fails when the body can't be read.
    pub async fn read(request: &mut Request) -> laravel::Result<Self> {
        request.load_input().await?;
        let body: IndexMap<String, Value> = request.parse()?;
        let body_order: Vec<String> = request
            .content()
            .and_then(|bytes| serde_json::from_slice::<IndexMap<String, Value>>(bytes).ok())
            .map(|body| body.into_keys().collect())
            .unwrap_or_default();

        let mut fields = IndexMap::with_capacity(body.len());
        for key in body_order.iter().chain(body.keys()) {
            if let Some(value) = body.get(key)
                && !fields.contains_key(key)
            {
                fields.insert(key.clone(), value.clone());
            }
        }
        for (key, value) in Self::query(request).fields {
            fields.entry(key).or_insert(value);
        }

        Ok(Self { fields })
    }

    /// Input that didn't come as a form or an API body: the parameters or the arguments of an MCP
    /// call.
    #[must_use]
    pub fn from_fields(fields: serde_json::Map<String, Value>) -> Self {
        Self {
            fields: fields.into_iter().collect(),
        }
    }

    /// A field as sent, `null` included: what a write sets, or clears.
    pub fn sent<T>(&self, field: &str, read: impl Fn(&Value) -> Option<T>) -> Sometimes<Option<T>> {
        match self.get(field) {
            None => Sometimes::Missing,
            Some(Value::Null) => Sometimes::Present(None),
            Some(value) => Sometimes::Present(read(value)),
        }
    }

    /// A field sent with a value: one left out or sent as `null` is left alone.
    pub fn filled<T>(&self, field: &str, read: impl Fn(&Value) -> Option<T>) -> Sometimes<T> {
        self.get(field)
            .filter(|value| !value.is_null())
            .and_then(read)
            .map_or(Sometimes::Missing, Sometimes::Present)
    }

    /// [`Self::filled`] for a nullable column, which a write then never clears.
    pub fn filled_as_some<T>(&self, field: &str, read: impl Fn(&Value) -> Option<T>) -> Sometimes<Option<T>> {
        match self.filled(field, read) {
            Sometimes::Present(value) => Sometimes::Present(Some(value)),
            Sometimes::Missing => Sometimes::Missing,
        }
    }

    /// The query string alone (`$request->query()`), for a request whose body is never read.
    #[must_use]
    pub fn query(request: &Request) -> Self {
        Self {
            fields: parse_query(request.uri().query().unwrap_or_default()),
        }
    }

    /// `$request->merge([$field => $value])`: replaces the field's value where it stands, or adds it
    /// last.
    pub fn merge(&mut self, field: &str, value: Value) {
        self.fields.insert(field.to_owned(), value);
    }

    #[must_use]
    pub fn get(&self, field: &str) -> Option<&Value> {
        self.fields.get(field)
    }

    #[must_use]
    pub fn has(&self, field: &str) -> bool {
        self.fields.contains_key(field)
    }

    /// `Arr::flatten(data_get($request->all(), $path))`: every value a dotted path with wildcards
    /// (`splits.*.label_ids.*`) reaches, lists flattened, as a list.
    #[must_use]
    pub fn reached(&self, path: &str) -> Value {
        fn flatten(value: &Value, out: &mut Vec<Value>) {
            match value {
                Value::Array(items) => items.iter().for_each(|item| flatten(item, out)),
                Value::Object(items) => items.values().for_each(|item| flatten(item, out)),
                _ => out.push(value.clone()),
            }
        }
        fn reach(value: &Value, segments: &[&str], out: &mut Vec<Value>) {
            let Some((segment, rest)) = segments.split_first() else {
                flatten(value, out);
                return;
            };
            match (*segment, value) {
                ("*", Value::Array(items)) => items.iter().for_each(|item| reach(item, rest, out)),
                ("*", Value::Object(items)) => items.values().for_each(|item| reach(item, rest, out)),
                (key, Value::Object(items)) => {
                    if let Some(item) = items.get(key) {
                        reach(item, rest, out);
                    }
                }
                (key, Value::Array(items)) => {
                    if let Some(item) = key.parse::<usize>().ok().and_then(|index| items.get(index)) {
                        reach(item, rest, out);
                    }
                }
                _ => {}
            }
        }

        let mut segments = path.split('.');
        let mut out = Vec::new();
        if let Some(root) = segments.next().and_then(|head| self.get(head)) {
            reach(root, &segments.collect::<Vec<_>>(), &mut out);
        }

        Value::Array(out)
    }

    /// The field's value when it holds text: what the PHP writers cast with `(string)`.
    #[must_use]
    pub fn text(&self, field: &str) -> Option<&str> {
        self.get(field).and_then(Value::as_str)
    }

    /// `$request->string('space')`: the space the request names, empty for the personal one.
    #[must_use]
    pub fn space(&self) -> String {
        self.get("space").map(cast_to_string).unwrap_or_default()
    }

    /// The names of the fields sent, in order (`sentFields`).
    fn sent_fields(&self) -> impl Iterator<Item = &str> {
        self.fields.keys().map(String::as_str)
    }
}

/// PHP's `parse_str` of a query string, as the `TrimStrings` and `ConvertEmptyStringsToNull`
/// middleware leave it: `+` is a space, a later key wins, `key[]` appends to a list and `key[k]`
/// sets one entry of it, at any depth (`key[0][]`). A list keyed `0`, `1`… in order reads as a
/// JSON list, any other as an object.
pub(crate) fn parse_query(query: &str) -> IndexMap<String, Value> {
    let mut root: IndexMap<String, Node> = IndexMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let (key, value) = (percent_decode(key), percent_decode(value));
        let value = match value.trim() {
            "" => Value::Null,
            trimmed => Value::String(trimmed.to_owned()),
        };

        let (name, path) = key_path(&key);
        if name.is_empty() {
            continue;
        }
        if path.is_empty() {
            root.insert(name.to_owned(), Node::Leaf(value));
            continue;
        }
        let node = root
            .entry(name.to_owned())
            .or_insert_with(|| Node::Branch(IndexMap::new()));
        node.insert(&path, value);
    }

    root.into_iter().map(|(name, node)| (name, node.into_value())).collect()
}

/// A query parameter's name and the entries its brackets name, as `parse_str` reads them:
/// `a[b][]` is `a` and `["b", ""]`. In the name, a dot or a space reads as `_`, and so does a `[`
/// that no `]` closes, after which the rest is kept as it is.
fn key_path(key: &str) -> (String, Vec<&str>) {
    let name = |text: &str| text.replace(['.', ' '], "_");
    let Some((head, mut rest)) = key.split_once('[') else {
        return (name(key), Vec::new());
    };
    if !rest.contains(']') {
        return (format!("{}_{rest}", name(head)), Vec::new());
    }

    let mut path = Vec::new();
    while let Some((entry, after)) = rest.split_once(']') {
        path.push(entry);
        match after.strip_prefix('[') {
            Some(next) => rest = next,
            None => break,
        }
    }

    (name(head), path)
}

/// One value of a parsed query string, before it reads as JSON.
enum Node {
    Leaf(Value),
    Branch(IndexMap<String, Node>),
}

impl Node {
    /// Sets the entry `path` names under this node, which becomes a list if it held a value.
    fn insert(&mut self, path: &[&str], value: Value) {
        let entries = self.entries();
        let key = match path[0] {
            "" => entries
                .keys()
                .filter_map(|key| key.parse::<u64>().ok())
                .max()
                .map_or(0, |max| max + 1)
                .to_string(),
            key => key.to_owned(),
        };

        if path.len() == 1 {
            entries.insert(key, Self::Leaf(value));
            return;
        }
        entries
            .entry(key)
            .or_insert_with(|| Self::Branch(IndexMap::new()))
            .insert(&path[1..], value);
    }

    fn entries(&mut self) -> &mut IndexMap<String, Self> {
        if let Self::Leaf(_) = self {
            *self = Self::Branch(IndexMap::new());
        }
        match self {
            Self::Branch(entries) => entries,
            Self::Leaf(_) => unreachable!("a leaf was just made a branch"),
        }
    }

    fn into_value(self) -> Value {
        match self {
            Self::Leaf(value) => value,
            Self::Branch(entries) => {
                let in_order = entries.keys().enumerate().all(|(index, key)| *key == index.to_string());
                if in_order {
                    Value::Array(entries.into_values().map(Self::into_value).collect())
                } else {
                    Value::Object(
                        entries
                            .into_iter()
                            .map(|(key, node)| (key, node.into_value()))
                            .collect(),
                    )
                }
            }
        }
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => decoded.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..=index + 2]).ok();
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => {
                        decoded.push(byte);
                        index += 2;
                    }
                    None => decoded.push(b'%'),
                }
            }
            byte => decoded.push(byte),
        }
        index += 1;
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

/// PHP's `(int)` of a value the `integer` rule let through.
#[must_use]
pub fn int_value(value: &Value) -> i64 {
    match value {
        Value::Bool(flag) => i64::from(*flag),
        Value::Number(number) => number
            .as_i64()
            .unwrap_or_else(|| number.as_f64().unwrap_or_default() as i64),
        _ => crate::rules::integer_input(&cast_to_string(value)).unwrap_or_default(),
    }
}

/// `filled($value) ? (string) $value : null`: what the writers keep of an optional text field.
#[must_use]
pub fn filled_text(value: Option<&Value>) -> Option<String> {
    value.filter(|value| !is_empty(value)).map(cast_to_string)
}

/// A text field's value.
#[must_use]
pub fn text_value(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

/// An id field's value, when it is a uuid.
#[must_use]
pub fn uuid_value(value: &Value) -> Option<laravel::str::Uuid> {
    value.as_str().and_then(crate::rules::laravel_uuid)
}

/// PHP's `(string)` of a scalar.
#[must_use]
pub fn cast_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) if number.is_f64() => float_text(number.as_f64().unwrap_or_default()),
        Value::Number(number) => number.to_string(),
        Value::Bool(true) => "1".to_owned(),
        Value::Bool(false) | Value::Null | Value::Array(_) | Value::Object(_) => String::new(),
    }
}

/// One rule of a field, as the PHP form requests write them.
pub enum Rule<'a> {
    /// Present and not empty. Implicit: runs on a missing or empty field.
    Required,
    /// Validate the field only when the request sends it.
    Sometimes,
    /// Skip the field's other rules when it is `null`.
    Nullable,
    /// Stop at the field's first failure.
    Bail,
    String,
    Integer,
    /// `integer:strict`: a whole number, never text or a flag that reads as one.
    StrictInteger,
    /// `numeric`: a number, or text `is_numeric` reads as one.
    Numeric,
    Boolean,
    /// `required_with:a,b`: required once any of these fields is filled. Implicit.
    RequiredWith(&'a [&'a str]),
    /// `required_without:field`: required while that field is empty. Implicit.
    RequiredWithout(&'a str),
    /// `required_if:field,value`: required while that field loosely equals the value. Implicit.
    RequiredIf(&'a str, &'a str),
    /// `prohibited`: sent empty, or not at all.
    Prohibited,
    /// `gt:n` with a number, on a `numeric` field.
    GreaterThan(i64),
    /// `decimal:min,max`: a number written with that many decimals.
    Decimal(u8, u8),
    /// `present`: sent, even empty. Implicit.
    Present,
    /// `array`: a list or an object.
    Array,
    /// `list`: an array keyed `0`, `1`… in order.
    List,
    /// `distinct`, on the items of a wildcard rule: no other item loosely equal to it, case aside
    /// too when `ignore_case`.
    Distinct {
        ignore_case: bool,
    },
    /// `max:n` with a fractional bound, on a `numeric` field.
    MaxNumber(f64),
    /// `max:n`: characters of text, the value of a number (on an `integer` field), items of a list.
    Max(i64),
    /// `min:n`, sized as [`Rule::Max`].
    Min(i64),
    /// `size:n`, sized as [`Rule::Max`].
    Size(i64),
    /// `Rule::in` and `Rule::enum` of a string-backed enum: "The selected … is invalid."
    OneOf(&'a [&'a str]),
    /// A closure rule: the message (`:attribute` included) when the value fails.
    Check(&'a dyn Fn(&Value) -> Option<String>),
    /// `exists` (or `unique`) with its lookup made, checked as [`Rule::Check`]: Laravel skips it
    /// once an earlier rule failed the field.
    Exists(&'a dyn Fn(&Value) -> Option<String>),
}

impl Rule<'_> {
    const fn is_implicit(&self) -> bool {
        matches!(
            self,
            Self::Required | Self::RequiredWith(_) | Self::RequiredWithout(_) | Self::RequiredIf(..) | Self::Present
        )
    }

    /// The rule's name, as a request's `messages()` keys it (`field.rule`).
    const fn name(&self) -> &'static str {
        match self {
            Self::Required => "required",
            Self::Sometimes => "sometimes",
            Self::Nullable => "nullable",
            Self::Bail => "bail",
            Self::String => "string",
            Self::Integer | Self::StrictInteger => "integer",
            Self::Numeric => "numeric",
            Self::Boolean => "boolean",
            Self::RequiredWith(_) => "required_with",
            Self::RequiredWithout(_) => "required_without",
            Self::RequiredIf(..) => "required_if",
            Self::Prohibited => "prohibited",
            Self::GreaterThan(_) => "gt",
            Self::Decimal(..) => "decimal",
            Self::Present => "present",
            Self::Array => "array",
            Self::List => "list",
            Self::Distinct { .. } => "distinct",
            Self::MaxNumber(_) | Self::Max(_) => "max",
            Self::Min(_) => "min",
            Self::Size(_) => "size",
            Self::OneOf(_) => "in",
            Self::Check(_) | Self::Exists(_) => "closure",
        }
    }

    /// What a custom message's `:min` and `:max` stand for.
    fn bound(&self) -> Option<String> {
        match self {
            // A rule has one bound, which its message calls `:min` or `:max`.
            Self::Max(bound) | Self::Min(bound) | Self::GreaterThan(bound) => Some(bound.to_string()),
            Self::MaxNumber(bound) => Some(bound.to_string()),
            _ => None,
        }
    }
}

/// Collects a request's errors in Laravel's order: each field's failures in its rules' order,
/// then the errors the request's `after` hooks add.
pub struct Validator<'a> {
    input: &'a ApiInput,
    known: Vec<&'a str>,
    errors: IndexMap<String, Vec<String>>,
    messages: IndexMap<String, String>,
    names: IndexMap<String, String>,
}

impl<'a> Validator<'a> {
    #[must_use]
    pub fn new(input: &'a ApiInput) -> Self {
        Self {
            input,
            known: vec!["space"],
            errors: IndexMap::new(),
            messages: IndexMap::new(),
            names: IndexMap::new(),
        }
    }

    /// What the messages call a field, or each item a wildcard reaches (`attributes()`).
    pub fn named(&mut self, field: impl Into<String>, name: impl Into<String>) -> &mut Self {
        self.names.insert(field.into(), name.into());
        self
    }

    /// A request's own message for a rule of a field (`messages()`, keyed `field.rule`), with
    /// `:attribute`, `:input`, `:min` and `:max` replaced as Laravel replaces them.
    pub fn message(&mut self, key: impl Into<String>, template: impl Into<String>) -> &mut Self {
        self.messages.insert(key.into(), template.into());
        self
    }

    /// Validates one field with its rules, as `Validator::validateAttribute` does for each.
    pub fn field(&mut self, field: &'a str, rules: &[Rule<'_>]) -> &mut Self {
        self.known.push(field);
        let shown = self.shown(field);
        self.attribute(field, &shown, self.input.get(field), &[], rules);

        self
    }

    /// Validates each item of a list field (`label_ids.*`): [`Self::wildcard`].
    pub fn items(&mut self, field: &str, rules: &[Rule<'_>]) -> &mut Self {
        self.wildcard(&format!("{field}.*"), rules)
    }

    /// Validates every attribute a wildcard rule (`splits.*.amount`) expands to, keyed
    /// `splits.0.amount`…, as `ValidationRuleParser::explodeWildcardRules` finds them. Laravel
    /// validates the expanded attributes after every plain field, one wildcard rule after another
    /// in the order they are written, so call this after the plain fields.
    pub fn wildcard(&mut self, pattern: &str, rules: &[Rule<'_>]) -> &mut Self {
        let Some((head, _)) = pattern.split_once(".*") else {
            let shown = self.shown(pattern);
            self.attribute(pattern, &shown, self.input.get(pattern), &[], rules);
            return self;
        };
        let Some(root) = self.input.get(head) else {
            return self;
        };
        let master = Value::Object([(head.to_owned(), with_escaped_keys(root))].into_iter().collect());
        let exact = wildcard_regex(pattern, true);
        // Only `distinct` looks at the other items, which a list of thousands has too many of.
        let compared = rules.iter().any(|rule| matches!(rule, Rule::Distinct { .. }));
        let leaves: Vec<(String, Value)> = if compared {
            dotted(&master)
                .into_iter()
                .filter(|(key, _)| exact.is_match(key))
                .collect()
        } else {
            Vec::new()
        };
        let name = self.names.get(pattern).cloned();

        for attribute in expanded_attributes(pattern, &master) {
            let siblings: Vec<&Value> = leaves
                .iter()
                .filter(|(key, _)| *key != attribute)
                .map(|(_, value)| value)
                .collect();
            let field = unescaped(&attribute);
            let shown = name.clone().unwrap_or_else(|| displayable(&field));
            self.attribute(&field, &shown, value_at(&master, &attribute), &siblings, rules);
        }

        self
    }

    /// `getDisplayableAttribute` of a field that isn't an item of a list.
    fn shown(&self, field: &str) -> String {
        self.names.get(field).cloned().unwrap_or_else(|| displayable(field))
    }

    fn attribute(&mut self, field: &str, shown: &str, value: Option<&Value>, siblings: &[&Value], rules: &[Rule<'_>]) {
        let present = value.is_some();
        let blank = value.is_some_and(is_blank);
        let bail = rules.iter().any(|rule| matches!(rule, Rule::Bail));
        let sometimes = rules.iter().any(|rule| matches!(rule, Rule::Sometimes));
        let nullable = rules.iter().any(|rule| matches!(rule, Rule::Nullable));
        let unit = Unit::of(rules);

        if sometimes && !present {
            return;
        }

        for rule in rules {
            let implicit = rule.is_implicit();
            if !implicit && (!present || blank || (nullable && value.is_some_and(Value::is_null))) {
                continue;
            }
            if matches!(rule, Rule::Exists(_)) && self.errors.contains_key(field) {
                continue;
            }

            let message = match rule {
                Rule::RequiredWith(others) => self.required_with(field, value, others),
                Rule::RequiredWithout(other) => {
                    (value.is_none_or(is_empty) && self.input.get(other).is_none_or(is_empty)).then(|| {
                        format!(
                            "The {shown} field is required when {} is not present.",
                            other.replace('_', " ")
                        )
                    })
                }
                Rule::RequiredIf(other, expected) => self.required_if(field, value, other, expected),
                Rule::Present => (!present).then(|| format!("The {shown} field must be present.")),
                Rule::Distinct { ignore_case } => duplicated(value, siblings, *ignore_case)
                    .then(|| format!("The {shown} field has a duplicate value.")),
                _ => failure(rule, shown, value, unit),
            };
            if let Some(message) = message {
                let message = self.custom(field, shown, rule, value).unwrap_or(message);
                self.errors.entry(field.to_owned()).or_default().push(message);
                if bail || implicit {
                    break;
                }
            }
        }
    }

    /// The request's own message for `rule` failing `field`, when it has one.
    fn custom(&self, field: &str, shown: &str, rule: &Rule<'_>, value: Option<&Value>) -> Option<String> {
        let template = self.messages.get(&format!("{field}.{}", rule.name()))?;
        let input = value.map_or_else(String::new, cast_to_string);
        // In `makeReplacements`' order: the attribute, the input, then the rule's own.
        let mut message = template.replace(":attribute", shown).replace(":input", &input);
        if let Some(bound) = rule.bound() {
            message = message.replace(":min", &bound).replace(":max", &bound);
        }

        Some(message)
    }

    /// `validateRequiredIf`: empty while `other` loosely equals `expected`.
    fn required_if(&self, field: &str, value: Option<&Value>, other: &str, expected: &str) -> Option<String> {
        let applies = self
            .input
            .get(other)
            .is_some_and(|sent| loosely_equal(sent, &Value::String(expected.to_owned())));
        if !applies || !value.is_none_or(is_empty) {
            return None;
        }

        Some(format!(
            "The {} field is required when {} is {expected}.",
            displayable(field),
            displayable(other)
        ))
    }

    /// `validateRequiredWith`: empty while one of `others` is filled.
    fn required_with(&self, field: &str, value: Option<&Value>, others: &[&str]) -> Option<String> {
        let any_filled = others
            .iter()
            .any(|other| self.input.get(other).is_some_and(|value| !is_empty(value)));
        if !any_filled || !value.is_none_or(is_empty) {
            return None;
        }
        let values: Vec<String> = others.iter().map(|other| other.replace('_', " ")).collect();

        Some(format!(
            "The {} field is required when {} is present.",
            field.replace('_', " "),
            values.join(" / ")
        ))
    }

    /// Validates `field` when it applies (`exclude` otherwise): a field that doesn't is still
    /// not refused as unknown, and isn't written either.
    pub fn field_when(&mut self, applies: bool, field: &'a str, rules: &[Rule<'_>]) -> &mut Self {
        if applies {
            return self.field(field, rules);
        }

        self.known.push(field);
        self
    }

    /// Reports the errors in the order a request writes its rules in, for fields validated in
    /// another; one it doesn't name goes last.
    pub fn in_order(&mut self, fields: &[&str]) -> &mut Self {
        let place = |field: &String| fields.iter().position(|name| name == field).unwrap_or(fields.len());
        self.errors.sort_by(|one, _, other, _| place(one).cmp(&place(other)));
        self
    }

    /// Adds an error the way an `after` hook does: appended to the field's own messages.
    pub fn add(&mut self, field: impl Into<String>, message: impl Into<String>) -> &mut Self {
        self.errors.entry(field.into()).or_default().push(message.into());
        self
    }

    /// `unknownFieldRefusals`: every field the endpoint doesn't take, `space` aside.
    pub fn refuse_unknown_fields(&mut self) -> &mut Self {
        for (field, message) in self.unknown_field_refusals() {
            self.add(field, message);
        }

        self
    }

    /// Adds an `after` hook's refusals, merged by field beforehand so a later one replaced an
    /// earlier: `AddsRefusals::addRefusals`.
    pub fn add_refusals(&mut self, refusals: IndexMap<String, String>) -> &mut Self {
        for (field, message) in refusals {
            self.add(field, message);
        }

        self
    }

    /// The refusals [`Self::refuse_unknown_fields`] adds, keyed by field, for a request that merges
    /// them with its own before adding them.
    #[must_use]
    pub fn unknown_field_refusals(&self) -> IndexMap<String, String> {
        self.input
            .sent_fields()
            .filter(|field| !self.known.contains(field))
            .map(|field| {
                (
                    field.to_owned(),
                    format!("This endpoint does not take a {field} field."),
                )
            })
            .collect()
    }

    /// Whether nothing failed so far (`$validator->errors()->isEmpty()`).
    #[must_use]
    pub fn passes(&self) -> bool {
        self.errors.is_empty()
    }

    /// The first message of a field whose name starts so (`$validator->errors()->first('field*')`).
    #[must_use]
    pub fn first_error(&self, prefix: &str) -> Option<&str> {
        self.errors
            .iter()
            .find(|(field, _)| field.starts_with(prefix))
            .and_then(|(_, messages)| messages.first())
            .map(String::as_str)
    }

    /// The `422` when anything failed.
    ///
    /// # Errors
    ///
    /// Fails with the collected errors.
    pub fn finish(&mut self) -> laravel::Result<()> {
        if self.errors.is_empty() {
            return Ok(());
        }

        let mut invalid = InvalidInput::new();
        for (field, messages) in std::mem::take(&mut self.errors) {
            for message in messages {
                invalid.add(field.clone(), message);
            }
        }

        Err(invalid.into())
    }
}

/// `getDisplayableAttribute`: a field with its underscores as spaces, an item of a list
/// (`label_ids.0`) as it is.
fn displayable(field: &str) -> String {
    if field.contains('.') {
        return field.to_owned();
    }

    field.replace('_', " ")
}

/// The message a rule fails a value with, or `None` when it passes. `attribute` is the field as
/// [`displayable`] shows it.
fn failure(rule: &Rule<'_>, attribute: &str, value: Option<&Value>, unit: Unit) -> Option<String> {
    let value = value.unwrap_or(&Value::Null);

    match rule {
        Rule::Required => is_empty(value).then(|| format!("The {attribute} field is required.")),
        Rule::Sometimes
        | Rule::Nullable
        | Rule::Bail
        | Rule::RequiredWith(_)
        | Rule::RequiredWithout(_)
        | Rule::RequiredIf(..)
        | Rule::Present
        | Rule::Distinct { .. } => None,
        Rule::Prohibited => (!is_empty(value)).then(|| format!("The {attribute} field is prohibited.")),
        Rule::GreaterThan(bound) => {
            let greater = numeric_value(value).is_some_and(|_| size(value, unit) > *bound as f64);
            (!greater).then(|| format!("The {attribute} field must be greater than {bound}."))
        }
        Rule::Decimal(min, max) => {
            let places = decimal_places(value).filter(|places| (*min..=*max).contains(places));
            places
                .is_none()
                .then(|| format!("The {attribute} field must have {min}-{max} decimal places."))
        }
        Rule::Array => (!matches!(value, Value::Array(_) | Value::Object(_)))
            .then(|| format!("The {attribute} field must be an array.")),
        Rule::List => (!is_list(value)).then(|| format!("The {attribute} field must be a list.")),
        Rule::Numeric => numeric_value(value)
            .is_none()
            .then(|| format!("The {attribute} field must be a number.")),
        Rule::MaxNumber(max) => {
            let size = size(value, unit);
            (size > *max).then(|| format!("The {attribute} field must not be greater than {max}."))
        }
        Rule::String => (!value.is_string()).then(|| format!("The {attribute} field must be a string.")),
        Rule::Integer => (!is_integer(value)).then(|| format!("The {attribute} field must be an integer.")),
        Rule::StrictInteger => (!value.is_i64()).then(|| format!("The {attribute} field must be an integer.")),
        Rule::Boolean => (!is_boolean(value)).then(|| format!("The {attribute} field must be true or false.")),
        Rule::Max(max) => {
            let size = size(value, unit);
            (size > *max as f64).then(|| match unit {
                Unit::Characters => format!("The {attribute} field must not be greater than {max} characters."),
                Unit::Number => format!("The {attribute} field must not be greater than {max}."),
                Unit::Items => format!("The {attribute} field must not have more than {max} items."),
            })
        }
        Rule::Min(min) => {
            let size = size(value, unit);
            (size < *min as f64).then(|| match unit {
                Unit::Characters => format!("The {attribute} field must be at least {min} characters."),
                Unit::Number => format!("The {attribute} field must be at least {min}."),
                Unit::Items => format!("The {attribute} field must have at least {min} items."),
            })
        }
        Rule::Size(expected) => {
            let size = size(value, unit);
            (size != *expected as f64).then(|| match unit {
                Unit::Characters => format!("The {attribute} field must be {expected} characters."),
                Unit::Number => format!("The {attribute} field must be {expected}."),
                Unit::Items => format!("The {attribute} field must contain {expected} items."),
            })
        }
        Rule::OneOf(choices) => {
            let fits = matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_))
                && choices.contains(&cast_to_string(value).as_str());
            (!fits).then(|| format!("The selected {attribute} is invalid."))
        }
        Rule::Check(check) | Rule::Exists(check) => {
            check(value).map(|message| message.replace(":attribute", attribute))
        }
    }
}

/// `array_is_list`: an object keyed `0`, `1`… in order decodes to one too.
fn is_list(value: &Value) -> bool {
    match value {
        Value::Array(_) => true,
        Value::Object(fields) => fields.keys().enumerate().all(|(index, key)| *key == index.to_string()),
        _ => false,
    }
}

/// `validateDistinct`: `in_array` of the value among its siblings, loosely, text lowercased first
/// when `ignore_case`.
fn duplicated(value: Option<&Value>, siblings: &[&Value], ignore_case: bool) -> bool {
    let Some(value) = value else {
        return false;
    };
    let folded = |value: &Value| match value {
        Value::String(text) if ignore_case => Value::String(text.to_lowercase()),
        _ => value.clone(),
    };
    let value = folded(value);

    siblings.iter().any(|other| loosely_equal(&value, &folded(other)))
}

/// PHP 8's `==` between two input values: numbers and numeric text by their value, other text as
/// it is written.
fn loosely_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Null, other) | (other, Value::Null) => is_empty(other) || other == &Value::Bool(false),
        (Value::Bool(flag), other) | (other, Value::Bool(flag)) => *flag == !is_falsy(other),
        (Value::Array(_) | Value::Object(_), _) | (_, Value::Array(_) | Value::Object(_)) => left == right,
        (Value::String(left), Value::String(right)) => match (php_numeric_text(left), php_numeric_text(right)) {
            (Some(left), Some(right)) => left == right,
            _ => left == right,
        },
        _ => match (numeric_value(left), numeric_value(right)) {
            (Some(left), Some(right)) => left == right,
            _ => cast_to_string(left) == cast_to_string(right),
        },
    }
}

/// PHP's `(bool)` of a value, negated.
fn is_falsy(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(flag) => !flag,
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::String(text) => text.is_empty() || text == "0",
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
    }
}

fn php_numeric_text(text: &str) -> Option<f64> {
    numeric_value(&Value::String(text.to_owned()))
}

/// `data_set($data, $pattern, null, false)` as `ValidationData::initializeAttributeOnData` calls
/// it: every item a wildcard reaches gets the pattern's next key, `null` when missing, and an item
/// that isn't a list becomes one holding only that key.
fn fill(target: &mut Value, segments: &[&str]) {
    let Some((segment, rest)) = segments.split_first() else {
        return;
    };
    if *segment == "*" {
        if !matches!(target, Value::Array(_) | Value::Object(_)) {
            *target = Value::Array(Vec::new());
        }
        if !rest.is_empty() {
            match target {
                Value::Array(items) => items.iter_mut().for_each(|item| fill(item, rest)),
                Value::Object(items) => items.values_mut().for_each(|item| fill(item, rest)),
                _ => {}
            }
        }
        return;
    }

    if let Value::Array(items) = target {
        *target = Value::Object(
            std::mem::take(items)
                .into_iter()
                .enumerate()
                .map(|(index, item)| (index.to_string(), item))
                .collect(),
        );
    }
    match target {
        Value::Object(items) if rest.is_empty() => {
            items.entry((*segment).to_owned()).or_insert(Value::Null);
        }
        Value::Object(items) => fill(
            items
                .entry((*segment).to_owned())
                .or_insert_with(|| Value::Array(Vec::new())),
            rest,
        ),
        _ => {
            let mut inner = if rest.is_empty() {
                Value::Null
            } else {
                Value::Array(Vec::new())
            };
            fill(&mut inner, rest);
            let mut items = serde_json::Map::new();
            items.insert((*segment).to_owned(), inner);
            *target = Value::Object(items);
        }
    }
}

/// The attributes a wildcard rule expands to over `master`, in Laravel's order
/// (`explodeWildcardRules` over `initializeAndGatherData`): those the filled data holds, in
/// order, then those only a nested value reached, which `extractValuesForWildcards` appends.
fn expanded_attributes(pattern: &str, master: &Value) -> IndexSet<String> {
    let mut data = master.clone();
    if !pattern.ends_with('*') {
        fill(&mut data, &pattern.split('.').collect::<Vec<_>>());
    }
    let (exact, leading) = (wildcard_regex(pattern, true), wildcard_regex(pattern, false));

    let dotted = dotted(&data);
    let mut attributes: IndexSet<String> = dotted
        .iter()
        .filter(|(key, _)| exact.is_match(key))
        .map(|(key, _)| key.clone())
        .collect();
    for (key, _) in &dotted {
        if let Some(found) = leading.find(key)
            && exact.is_match(found.as_str())
        {
            attributes.insert(found.as_str().to_owned());
        }
    }

    attributes
}

/// A value whose keys hold no dot and aren't empty, so the dotted paths below reach every one of
/// them: a sender could otherwise hide an item from its rules (`Validator::parseData`). No two keys
/// become the same one.
fn with_escaped_keys(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(with_escaped_keys).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| (escaped(key), with_escaped_keys(value)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn escaped(key: &str) -> String {
    if key.is_empty() {
        return "\u{1}3".to_owned();
    }

    key.replace('\u{1}', "\u{1}1").replace('.', "\u{1}2")
}

fn unescaped(attribute: &str) -> String {
    attribute
        .replace("\u{1}3", "")
        .replace("\u{1}2", ".")
        .replace("\u{1}1", "\u{1}")
}

/// `Arr::dot`: every leaf under its dotted key, an empty list or object being a leaf.
fn dotted(value: &Value) -> Vec<(String, Value)> {
    fn walk(prefix: &str, value: &Value, out: &mut Vec<(String, Value)>) {
        let key = |child: &str| {
            if prefix.is_empty() {
                child.to_owned()
            } else {
                format!("{prefix}.{child}")
            }
        };
        match value {
            Value::Array(items) if !items.is_empty() => {
                for (index, item) in items.iter().enumerate() {
                    walk(&key(&index.to_string()), item, out);
                }
            }
            Value::Object(items) if !items.is_empty() => {
                for (child, item) in items {
                    walk(&key(child), item, out);
                }
            }
            _ => out.push((prefix.to_owned(), value.clone())),
        }
    }

    let mut out = Vec::new();
    walk("", value, &mut out);
    out
}

/// `Arr::get` of a dotted key, `None` when it isn't there (`Arr::has`).
fn value_at<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    key.split('.').try_fold(value, |value, segment| match value {
        Value::Object(items) => items.get(segment),
        Value::Array(items) => segment.parse::<usize>().ok().and_then(|index| items.get(index)),
        _ => None,
    })
}

/// The regex a wildcard rule matches its attributes with, each `*` one key: the whole attribute
/// when `exact`, else its start (`extractValuesForWildcards`).
fn wildcard_regex(pattern: &str, exact: bool) -> regex::Regex {
    let body = regex::escape(pattern).replace(r"\*", "[^.]+");

    regex::Regex::new(&format!("^{body}{}", if exact { "$" } else { "" })).expect("a wildcard pattern is a valid regex")
}

/// `validateRequired`: `null`, blank text and an empty list fail; `0` and `false` pass.
pub(crate) fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        Value::Number(_) | Value::Bool(_) => false,
    }
}

/// Laravel's `uuid`, for a [`Rule::Check`].
pub fn uuid(value: &Value) -> Option<String> {
    uuid_value(value)
        .is_none()
        .then(|| "The :attribute field must be a valid UUID.".to_owned())
}

/// Laravel's `date`, for a [`Rule::Check`]: a string, or a number, that `strtotime` reads and
/// whose day `date_parse` reads as a real one (`10 September 2026`, `2026-01-05 +1 week`; not
/// `tomorrow`, which names no day).
pub fn date(value: &Value) -> Option<String> {
    let readable = date_text(value).is_some_and(|text| date_parsing::is_date(&text));

    (!readable).then(|| "The :attribute field must be a valid date.".to_owned())
}

/// What PHP's date functions read a value as: a string as sent, a number as PHP prints it.
fn date_text(value: &Value) -> Option<String> {
    (value.is_string() || value.is_number()).then(|| cast_to_string(value))
}

/// `App\Rules\StorableDate`, for a [`Rule::Check`]: the year written, or else the one read, from
/// 1900 to 9999. A value that is no date at all is left to [`date`].
pub fn storable_date(value: &Value) -> Option<String> {
    const MIN_YEAR: i64 = 1900;
    const MAX_YEAR: i64 = 9999;

    let year = date_parsing::storable_year(value.as_str()?)?;

    (!(MIN_YEAR..=MAX_YEAR).contains(&year)).then(|| {
        translate("The :attribute must be a date between :min and :max.")
            .replace(":min", &MIN_YEAR.to_string())
            .replace(":max", &MAX_YEAR.to_string())
    })
}

/// `date_format:Y-m-d`, for a [`Rule::Check`].
pub fn date_format(value: &Value) -> Option<String> {
    let exact = value.as_str().and_then(strict_day).is_some();

    (!exact).then(|| "The :attribute field must match the format Y-m-d.".to_owned())
}

/// What `Carbon::parse` makes of a value, as the date comparisons and the writes read it: a
/// number is a Unix timestamp, a string what PHP's date parser reads in it.
pub fn carbon_moment(value: &Value) -> Option<date_parsing::Moment> {
    match value {
        Value::Number(number) => Some(date_parsing::carbon_timestamp(&match number.as_f64() {
            // `number_format($timestamp, 6, '.', '')`.
            Some(float) if !number.is_i64() && !number.is_u64() => format!("{float:.6}"),
            _ => number.to_string(),
        })),
        Value::String(text) => date_parsing::carbon_parse(text, laravel::now().timestamp()),
        _ => None,
    }
}

/// The day `Carbon::parse` reads in a value, where it is: `toDateString()`.
pub fn lenient_day(value: &Value) -> Option<Date> {
    carbon_moment(value)?.date()
}

/// `CarbonImmutable::createFromFormat('!Y-m-d', …)`: a year of up to four digits, then a month
/// and a day of one or two digits each, either of which may overflow into the next.
pub fn overflowing_ymd(text: &str) -> Option<Date> {
    let mut parts = text.splitn(3, '-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |part: &str, lengths: std::ops::RangeInclusive<usize>| {
        lengths.contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !(digits(year, 1..=4) && digits(month, 1..=2) && digits(day, 1..=2)) {
        return None;
    }

    let months = month.parse::<i64>().ok()? - 1;
    let days = day.parse::<i64>().ok()? - 1;
    Date::new(year.parse().ok()?, 1, 1)
        .ok()?
        .checked_add(laravel::time::Span::new().months(months))
        .ok()?
        .checked_add(laravel::time::Span::new().days(days))
        .ok()
}

/// `getDateTimeWithOptionalFormat('Y-m-d', …)`: `createFromFormat('!Y-m-d')`, or `Carbon::parse`,
/// which reads a number as a Unix timestamp (`100` is the 1st of January 1970).
pub fn formatted_day(value: &Value) -> Option<Date> {
    if let Some(seconds) = value.as_f64().filter(|_| !value.is_i64()) {
        return lenient_day(&Value::from(seconds.floor() as i64));
    }
    let Some(text) = value.as_str() else {
        return lenient_day(value);
    };

    overflowing_ymd(text).or_else(|| lenient_day(value))
}

/// Text with nothing in it (`presentOrRuleIsImplicit`), which only an implicit rule refuses. The API
/// never sees one, its middleware reads it as null; an MCP tool does.
fn is_blank(value: &Value) -> bool {
    value.as_str().is_some_and(|text| text.trim().is_empty())
}

/// `after_or_equal:from` on a field with `date_format:Y-m-d`: the `from` sent, read the same way.
/// With no `from` there is nothing to be after; an empty one reads as this moment, and `to` is a
/// midnight, so it must be a later day. Spaces alone are no date, so nothing is after them.
pub fn on_or_after_from(to: &Value, from: Option<&Value>) -> Option<String> {
    let fits = match from.filter(|from| !from.is_null()) {
        None => to.is_string() || to.is_number(),
        Some(Value::String(from)) if from.is_empty() => formatted_day(to).is_some_and(|to| to > laravel::now().date()),
        Some(from) => {
            (to.is_string() || to.is_number())
                && formatted_day(to)
                    .zip(formatted_day(from))
                    .is_some_and(|(to, from)| to >= from)
        }
    };

    (!fits).then(|| "The :attribute field must be a date after or equal to from.".to_owned())
}

/// `after_or_equal:<bound>`, for a [`Rule::Check`]: the value's moment and the bound's, as
/// `Date::parse` reads them, compared to the second.
pub fn on_or_after(bound: &'static str) -> impl Fn(&Value) -> Option<String> {
    move |value| {
        let fits = compared_to(value, bound).is_some_and(std::cmp::Ordering::is_ge);
        (!fits).then(|| format!("The :attribute field must be a date after or equal to {bound}."))
    }
}

/// `before_or_equal:<bound>`, for a [`Rule::Check`], as [`on_or_after`] compares.
pub fn on_or_before(bound: &'static str) -> impl Fn(&Value) -> Option<String> {
    move |value| {
        let fits = compared_to(value, bound).is_some_and(std::cmp::Ordering::is_le);
        (!fits).then(|| format!("The :attribute field must be a date before or equal to {bound}."))
    }
}

/// `compareDates`: how the value's timestamp compares to the bound's, `None` for a value that is
/// neither a string nor a number.
fn compared_to(value: &Value, bound: &str) -> Option<std::cmp::Ordering> {
    if !(value.is_string() || value.is_number()) {
        return None;
    }
    let bound = date_parsing::comparison_timestamp(bound, laravel::now().timestamp());

    Some(date_parsing::compare_timestamps(
        carbon_moment(value).map(|moment| moment.timestamp()),
        bound,
    ))
}

/// `validateDecimal`: a number's decimal places as written, `^[+-]?\d*\.?(\d*)$`, so `1e1` has
/// none to count. A JSON number is written as PHP's `(string)` writes the float or int it decodes
/// to.
fn decimal_places(value: &Value) -> Option<u8> {
    numeric_value(value)?;
    let written = match value {
        Value::Number(number) => match number.as_f64() {
            Some(float) if !number.is_i64() && !number.is_u64() && float.fract() == 0.0 && float.abs() < 1e15 => {
                format!("{float:.0}")
            }
            _ => number.to_string(),
        },
        _ => cast_to_string(value),
    };
    let unsigned = written.strip_prefix(['+', '-']).unwrap_or(&written);
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let plain = whole.bytes().chain(fraction.bytes()).all(|byte| byte.is_ascii_digit());

    plain.then(|| u8::try_from(fraction.len()).unwrap_or(u8::MAX))
}

/// `filter_var($value, FILTER_VALIDATE_INT) !== false`.
fn is_integer(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        // PHP writes a float of 15 digits or more with an exponent, which is no integer.
        Value::Number(number) => {
            number.is_i64()
                || number
                    .as_f64()
                    .is_some_and(|float| float.fract() == 0.0 && float.abs() < 1e14)
        }
        Value::String(text) => crate::rules::integer_input(text).is_some(),
        Value::Null | Value::Array(_) | Value::Object(_) => false,
    }
}

/// `validateBoolean`: `true`, `false`, `0`, `1`, `"0"` and `"1"`.
fn is_boolean(value: &Value) -> bool {
    match value {
        Value::Bool(_) => true,
        Value::Number(number) => number.as_i64().is_some_and(|number| number == 0 || number == 1),
        Value::String(text) => text == "0" || text == "1",
        Value::Null | Value::Array(_) | Value::Object(_) => false,
    }
}

/// The number `is_numeric` sees in a value: a JSON number or numeric text, not a boolean.
pub(super) fn numeric_value(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok().filter(|number| number.is_finite()),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

/// `getAttributeType`: what a size rule's message counts, which the field's rules decide whatever
/// its value is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Characters,
    Number,
    Items,
}

impl Unit {
    fn of(rules: &[Rule<'_>]) -> Self {
        if rules
            .iter()
            .any(|rule| matches!(rule, Rule::Integer | Rule::StrictInteger | Rule::Numeric))
        {
            Self::Number
        } else if rules.iter().any(|rule| matches!(rule, Rule::Array)) {
            Self::Items
        } else {
            Self::Characters
        }
    }
}

/// `getSize`: a number's value when the rules make it numeric, a list's items, else text's
/// characters.
fn size(value: &Value, unit: Unit) -> f64 {
    match value {
        _ if unit == Unit::Number
            && let Some(number) = numeric_value(value) =>
        {
            number
        }
        Value::Array(items) => items.len() as f64,
        Value::Object(fields) => fields.len() as f64,
        _ => cast_to_string(value).chars().count() as f64,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_wildcard_rule_reaches_an_item_whatever_its_key() {
        // The attributes PHP's validator fails for each.
        for (items, failing) in [
            (json!({ "": "x" }), &["ids."][..]),
            (json!({ ".b": "x" }), &["ids..b"]),
            (json!({ "a.b": "x", "a": 1 }), &["ids.a.b"]),
            (json!({ "a.": "x", "*": "x" }), &["ids.a.", "ids.*"]),
            (json!({ "": { "q": "x" } }), &["ids."]),
            (json!({ "\u{1}2": 1, ".": "x" }), &["ids.."]),
            (json!({ "\u{1}3": 1, "": "x" }), &["ids."]),
        ] {
            let errors = errors_of(json!({ "ids": items }), |validator| {
                validator.items("ids", &[Rule::Integer]);
            });
            let failed: Vec<&str> = errors.iter().map(|(field, _)| field.as_str()).collect();
            assert_eq!(failed, failing, "{items}");
        }
    }

    #[test]
    fn a_list_field_counts_items_in_its_message_even_for_text() {
        assert_eq!(
            failure(&Rule::Min(2), "splits", Some(&json!("x")), Unit::of(&[Rule::Array])).as_deref(),
            Some("The splits field must have at least 2 items.")
        );
    }

    #[test]
    fn the_size_message_follows_the_rules_before_the_value() {
        let limit = |value: Value| failure(&Rule::Min(1), "limit", Some(&value), Unit::Number);

        assert_eq!(
            limit(Value::Null).as_deref(),
            Some("The limit field must be at least 1.")
        );
        assert_eq!(
            limit(json!("0")).as_deref(),
            Some("The limit field must be at least 1.")
        );
        assert_eq!(limit(json!([])).as_deref(), Some("The limit field must be at least 1."));
        assert_eq!(
            failure(&Rule::Min(2), "name", Some(&json!("a")), Unit::Characters).as_deref(),
            Some("The name field must be at least 2 characters.")
        );
    }

    #[test]
    fn a_date_comparison_reads_an_overflowing_day_as_carbon_does() {
        use laravel::time::civil::date;

        let day = |text: &str| date_parsing::carbon_parse(text, laravel::time::Timestamp::UNIX_EPOCH)?.date();
        assert_eq!(day("2026-02-30"), Some(date(2026, 3, 2)));
        assert_eq!(day("2026-1-5"), Some(date(2026, 1, 5)));
        assert_eq!(day("2026-01-05T10:00:00"), Some(date(2026, 1, 5)));
        assert_eq!(day("nope"), None);
        assert_eq!(overflowing_ymd("2026-01-05T10:00"), None);
        assert_eq!(overflowing_ymd("2026-001-05"), None);
        assert_eq!(overflowing_ymd("26-3-1"), Some(date(26, 3, 1)));
        assert_eq!(overflowing_ymd("02026-03-01"), None);
        assert_eq!(lenient_day(&json!(7)), Some(date(1970, 1, 1)));
        assert_eq!(super::date(&json!("262004-08-10")), None);
        assert_eq!(
            date_parsing::compare_timestamps(None, Some(-2_208_988_800)),
            std::cmp::Ordering::Less,
            "a value Carbon can't read is before 1900-01-01"
        );
    }

    #[test]
    fn a_wildcard_rule_expands_and_orders_its_attributes_as_laravel_does() {
        let input = ApiInput {
            fields: [(
                "splits".to_owned(),
                json!([{ "amount": [1] }, { "amount": 5, "label_ids": ["a", "A", ["x"]] }, 7]),
            )]
            .into_iter()
            .collect(),
        };
        let mut validator = Validator::new(&input);
        validator
            .wildcard("splits.*.amount", &[Rule::Required, Rule::Integer])
            .wildcard(
                "splits.*.label_ids.*",
                &[Rule::String, Rule::Distinct { ignore_case: true }],
            );

        let errors: Vec<(&str, &str)> = validator
            .errors
            .iter()
            .flat_map(|(field, messages)| messages.iter().map(move |message| (field.as_str(), message.as_str())))
            .collect();
        assert_eq!(
            errors,
            [
                ("splits.2.amount", "The splits.2.amount field is required."),
                ("splits.0.amount", "The splits.0.amount field must be an integer."),
                (
                    "splits.1.label_ids.0",
                    "The splits.1.label_ids.0 field has a duplicate value."
                ),
                (
                    "splits.1.label_ids.1",
                    "The splits.1.label_ids.1 field has a duplicate value."
                ),
                (
                    "splits.1.label_ids.2",
                    "The splits.1.label_ids.2 field must be a string."
                ),
            ]
        );
    }

    #[test]
    fn an_exists_lookup_is_skipped_once_an_earlier_rule_failed() {
        let input = ApiInput {
            fields: [("loan".to_owned(), json!(-1)), ("bank".to_owned(), json!("x"))]
                .into_iter()
                .collect(),
        };
        let missing = |_: &Value| Some("The selected :attribute is invalid.".to_owned());
        let mut validator = Validator::new(&input);
        validator
            .field("loan", &[Rule::String, Rule::Exists(&missing)])
            .field("bank", &[Rule::String, Rule::Exists(&missing)]);

        assert_eq!(
            validator.errors.get("loan"),
            Some(&vec!["The loan field must be a string.".to_owned()])
        );
        assert_eq!(
            validator.errors.get("bank"),
            Some(&vec!["The selected bank is invalid.".to_owned()])
        );
    }

    #[test]
    fn required_with_asks_for_a_field_once_another_is_filled() {
        let input = ApiInput {
            fields: [("payment_due_date".to_owned(), json!("2026-01-20"))]
                .into_iter()
                .collect(),
        };
        let mut validator = Validator::new(&input);
        validator
            .field(
                "statement_closing_date",
                &[
                    Rule::Nullable,
                    Rule::RequiredWith(&["payment_due_date"]),
                    Rule::Check(&date_format),
                ],
            )
            .field(
                "payment_due_date",
                &[
                    Rule::Nullable,
                    Rule::RequiredWith(&["statement_closing_date"]),
                    Rule::Check(&date_format),
                ],
            );

        assert_eq!(
            validator.errors.get("statement_closing_date"),
            Some(&vec![
                "The statement closing date field is required when payment due date is present.".to_owned()
            ])
        );
        assert!(!validator.errors.contains_key("payment_due_date"));
    }

    #[test]
    fn the_query_string_reads_indexed_and_appended_lists_as_parse_str_does() {
        let fields =
            parse_query("label_ids%5B0%5D=a&label_ids%5B1%5D=b&tags[]=x&tags[]=&named[k]=v&plain=+q+&deep[0][0]=z");

        assert_eq!(fields.get("label_ids"), Some(&json!(["a", "b"])));
        assert_eq!(fields.get("tags"), Some(&json!(["x", null])));
        assert_eq!(fields.get("named"), Some(&json!({ "k": "v" })));
        assert_eq!(fields.get("plain"), Some(&json!("q")));
        assert_eq!(fields.get("deep"), Some(&json!([["z"]])));
        let renamed = parse_query("a.b=1&c+d=2&e[f=3");
        assert_eq!(
            renamed.keys().map(String::as_str).collect::<Vec<_>>(),
            ["a_b", "c_d", "e_f"]
        );
        assert_eq!(
            fields.keys().map(String::as_str).collect::<Vec<_>>(),
            ["label_ids", "tags", "named", "plain", "deep"]
        );
    }

    #[test]
    fn numeric_fields_are_sized_by_their_value() {
        assert_eq!(
            failure(&Rule::Numeric, "area value", Some(&json!("12.5")), Unit::Number),
            None
        );
        assert_eq!(
            failure(&Rule::Numeric, "area value", Some(&json!(true)), Unit::Number).as_deref(),
            Some("The area value field must be a number.")
        );
        assert_eq!(
            failure(
                &Rule::MaxNumber(99_999_999.99),
                "area value",
                Some(&json!(100_000_000)),
                Unit::Number
            )
            .as_deref(),
            Some("The area value field must not be greater than 99999999.99.")
        );
    }

    #[test]
    fn integers_are_what_filter_var_accepts() {
        for accepted in [
            json!(5),
            json!(-5),
            json!("5"),
            json!("-0"),
            json!(" 7 "),
            json!(true),
            json!(5.0),
        ] {
            assert!(is_integer(&accepted), "{accepted}");
        }
        for refused in [
            json!(5.5),
            json!("05"),
            json!("5a"),
            json!(""),
            json!(false),
            json!(null),
            json!([1]),
        ] {
            assert!(!is_integer(&refused), "{refused}");
        }
    }

    #[test]
    fn booleans_are_what_laravel_accepts() {
        for accepted in [json!(true), json!(false), json!(0), json!(1), json!("0"), json!("1")] {
            assert!(is_boolean(&accepted), "{accepted}");
        }
        for refused in [json!("true"), json!(2), json!(null), json!("yes")] {
            assert!(!is_boolean(&refused), "{refused}");
        }
    }

    fn errors_of(input: serde_json::Value, validate: impl Fn(&mut Validator<'_>)) -> Vec<(String, String)> {
        let input = ApiInput {
            fields: input
                .as_object()
                .map(|fields| fields.clone().into_iter().collect())
                .unwrap_or_default(),
        };
        let mut validator = Validator::new(&input);
        validate(&mut validator);

        validator
            .errors
            .iter()
            .flat_map(|(field, messages)| messages.iter().map(move |message| (field.clone(), message.clone())))
            .collect()
    }

    #[test]
    fn prohibited_fails_a_filled_value_only() {
        for (value, fails) in [
            (json!(0), true),
            (json!(false), true),
            (json!(null), false),
            (json!([]), false),
        ] {
            let errors = errors_of(json!({ "target_amount": value }), |validator| {
                validator.field("target_amount", &[Rule::Prohibited]);
            });
            assert_eq!(!errors.is_empty(), fails, "{value}");
        }
        assert!(
            errors_of(json!({}), |validator| {
                validator.field("target_amount", &[Rule::Prohibited]);
            })
            .is_empty()
        );
    }

    #[test]
    fn required_if_applies_while_the_other_field_loosely_equals_the_value() {
        let rules = [
            Rule::Nullable,
            Rule::RequiredIf("monthly_target_type", "amount"),
            Rule::Integer,
        ];
        assert_eq!(
            errors_of(
                json!({ "monthly_target_type": "amount", "monthly_target_amount": null }),
                |validator| {
                    validator.field("monthly_target_amount", &rules);
                }
            ),
            [(
                "monthly_target_amount".to_owned(),
                "The monthly target amount field is required when monthly target type is amount.".to_owned()
            )]
        );
        assert!(
            errors_of(json!({ "monthly_target_type": "income_rate" }), |validator| {
                validator.field("monthly_target_amount", &rules);
            })
            .is_empty()
        );
    }

    #[test]
    fn greater_than_and_decimal_read_a_number_as_php_writes_it() {
        let rate = |value: serde_json::Value| {
            errors_of(json!({ "rate": value }), |validator| {
                validator.field("rate", &[Rule::Numeric, Rule::GreaterThan(0), Rule::Decimal(0, 2)]);
            })
            .into_iter()
            .map(|(_, message)| message)
            .collect::<Vec<_>>()
        };
        assert!(rate(json!(15)).is_empty());
        assert!(rate(json!(15.0)).is_empty());
        assert!(rate(json!("12.50")).is_empty());
        assert_eq!(rate(json!(10.555)), ["The rate field must have 0-2 decimal places."]);
        assert_eq!(rate(json!("1e1")), ["The rate field must have 0-2 decimal places."]);
        assert_eq!(rate(json!(0)), ["The rate field must be greater than 0."]);
        assert_eq!(
            rate(json!("x")),
            [
                "The rate field must be a number.",
                "The rate field must be greater than 0.",
                "The rate field must have 0-2 decimal places."
            ]
        );
    }

    #[test]
    fn a_custom_message_replaces_the_rule_and_its_placeholders() {
        let errors = errors_of(json!({ "target_amount": 0 }), |validator| {
            validator
                .message(
                    "target_amount.min",
                    ":attribute is in minor units: at least :min, not :input.",
                )
                .field("target_amount", &[Rule::Integer, Rule::Min(1)]);
        });
        assert_eq!(
            errors,
            [(
                "target_amount".to_owned(),
                "target amount is in minor units: at least 1, not 0.".to_owned()
            )]
        );
    }

    #[test]
    fn an_american_date_is_a_valid_date_and_carbon_reads_it_overflowing() {
        use laravel::time::civil::date;

        let invalid = Some("The :attribute field must be a valid date.".to_owned());
        assert_eq!(super::date(&json!("10/01/2026")), None);
        assert_eq!(super::date(&json!("2/30/2026")), invalid);
        assert_eq!(super::date(&json!("13/01/2026")), invalid);
        let day = |text: &str| date_parsing::carbon_parse(text, laravel::time::Timestamp::UNIX_EPOCH)?.date();
        assert_eq!(day("2/30/2026"), Some(date(2026, 3, 2)));
        assert_eq!(day("10/01/2026"), Some(date(2026, 10, 1)));
    }
}
