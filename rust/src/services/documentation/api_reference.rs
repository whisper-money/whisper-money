//! `ApiReference` and `OpenApiDocument`: the endpoint reference of the public API, as documentation
//! pages generated from its OpenAPI spec: an index, and one page per resource group (an OpenAPI tag)
//! with every endpoint in it. English only.
//!
//! `api:docs` writes them under the documentation root. The output depends on the spec alone, in the
//! spec's order, so the pages are the PHP app's byte for byte: the spec is the one Scramble generates
//! for it (`resources/api/openapi.json`, kept in step by `OpenApiRustSpecTest`), read as PHP reads a
//! decoded array.

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::rules::php_int_cast;
use crate::support::php_json::{self, Flags};
use crate::support::{php_str, php_value};

/// The spec Scramble generates for the PHP app, encoded as `OpenApiController` encodes it, with the
/// app URL left as `{{APP_URL}}`. `tests/Feature/Api/V1/OpenApiRustSpecTest.php` keeps it in step
/// with PHP and regenerates it.
pub const OPEN_API_SPEC: &str = include_str!("../../../resources/api/openapi.json");

/// Where the group pages go, relative to the documentation root: the reference index is the
/// `api/reference` page and each group a page nested under it.
pub const GROUPS_DIRECTORY: &str = "60-integrations/20-api/80-reference";

const INDEX_FILE: &str = "60-integrations/20-api/80-reference-en.md";

/// Fixed rather than read from the app URL, so the pages read the same wherever they are generated.
const BASE_URL: &str = "https://whisper.money/api/v1";

const NOTICE: &str = "<!-- Generated from the OpenAPI spec by `php artisan api:docs`. Do not edit by hand. -->";

/// The example requests send `$WHISPER_MONEY_TOKEN`, so every page says where it comes from for a
/// reader who lands on it from a search.
const TOKEN_NOTE: &str = "The example requests read your personal token from `$WHISPER_MONEY_TOKEN`: run `export WHISPER_MONEY_TOKEN=wm_api_your_token_here` before pasting them.";

/// Values for a string schema without an example of its own, by format.
const STRING_EXAMPLES: [(&str, &str); 5] = [
    ("uuid", "0199a3f2-6c1e-7b4d-9a8e-2f5c1d3b4a60"),
    ("date-time", "2026-01-15T09:30:00+00:00"),
    ("date", "2026-01-15"),
    ("uri", "https://whisper.money"),
    ("email", "jane@example.com"),
];

/// A schema, parameter, response or any other node of the spec.
type Node = Map<String, Value>;

/// One row of a fields table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: String,
    pub required: bool,
    pub description: String,
}

/// Read access to a decoded OpenAPI document: `$ref`s followed, schemas described as a type label,
/// flattened into a field list, or turned into an example value. Every made-up example is a fixed
/// value, so the pages generated from the same spec are always identical.
pub struct OpenApiDocument {
    spec: Value,
}

impl OpenApiDocument {
    #[must_use]
    pub fn new(spec: Value) -> Self {
        Self { spec }
    }

    /// The spec's tags, in order.
    fn tags(&self) -> impl Iterator<Item = &Value> {
        self.spec.get("tags").map(values_of).into_iter().flatten()
    }

    /// The spec's paths, each with its operations by method.
    fn paths(&self) -> Node {
        as_node(self.spec.get("paths"))
    }

    /// The object a `$ref` points at, or the node itself when it is not one.
    #[must_use]
    pub fn resolve(&self, node: &Node) -> Node {
        let Some(reference) = node.get("$ref").and_then(Value::as_str).filter(|r| r.starts_with("#/")) else {
            return node.clone();
        };

        match arr_get(&self.spec, &reference[2..].replace('/', ".")) {
            Some(target) if is_array(target) => self.resolve(&as_node(Some(target))),
            _ => Node::new(),
        }
    }

    /// `string`, `integer`, `string (uuid)`, `array of Space`, `"a" | "b"`.
    #[must_use]
    pub fn type_label(&self, schema: &Node) -> String {
        let schema = without_null_alternative(schema);
        let is_reference = schema.get("$ref").is_some_and(Value::is_string);

        if !is_reference && let Some(values) = schema.get("enum").filter(|values| is_array(values)) {
            return values_of(values)
                .map(|value| php_json::encode(&php_value::as_php_array(value)))
                .collect::<Vec<_>>()
                .join(" | ");
        }

        if !is_reference && schema_type(&schema) == "array" {
            return format!("array of {}", self.type_label(&as_node(schema.get("items"))));
        }

        let label = single_type_label(&schema);
        if is_nullable(&schema) {
            format!("{label} or null")
        } else {
            label
        }
    }

    /// Every property of an object schema, nested objects and the objects in arrays spelled out as
    /// `parent.child` and `items[].child`.
    #[must_use]
    pub fn fields(&self, schema: &Node, prefix: &str) -> Vec<Field> {
        let schema = self.resolve(schema);
        let required = schema.get("required").filter(|required| is_array(required));
        let mut fields = Vec::new();

        for (name, property) in properties(&schema) {
            let property = as_node(Some(property));
            let path = format!("{prefix}{name}");

            fields.push(Field {
                name: path.clone(),
                kind: self.type_label(&property),
                required: required.is_some_and(|required| contains_text(required, name)),
                description: self.description(&property),
            });
            fields.extend(self.nested_fields(&property, &path));
        }

        fields
    }

    /// An example value for the schema: its own example when it has one, a value built from its
    /// properties or items when it is an object or an array, and a fixed placeholder for its type
    /// otherwise.
    #[must_use]
    pub fn example(&self, schema: &Node) -> Value {
        let resolved = self.resolve(&without_null_alternative(schema));

        if let Some(example) = resolved.get("example") {
            return example.clone();
        }
        if let Some(examples) = resolved
            .get("examples")
            .filter(|examples| is_array(examples) && !is_empty_array(examples))
        {
            return first(examples);
        }

        match schema_type(&resolved).as_str() {
            "object" => self.object_example(&resolved),
            "array" => Value::Array(vec![self.example(&as_node(resolved.get("items")))]),
            _ => scalar_example(&resolved),
        }
    }

    /// An example request body: its required fields and the optional ones that carry an example of
    /// their own. A body with fields for several cases (an account of any type) would otherwise show
    /// them all at once.
    #[must_use]
    pub fn request_example(&self, schema: &Node) -> Value {
        let resolved = self.resolve(schema);

        if resolved.contains_key("example") || schema_type(&resolved) != "object" {
            return self.example(schema);
        }

        let required = resolved.get("required").filter(|required| is_array(required));
        let properties = as_node(resolved.get("properties"));
        let Value::Object(example) = self.object_example(&resolved) else {
            return Value::Object(Map::new());
        };

        Value::Object(
            example
                .into_iter()
                .filter(|(name, _)| {
                    required.is_some_and(|required| contains_text(required, name))
                        || self.has_own_example(&as_node(properties.get(name)))
                })
                .collect(),
        )
    }

    /// The description, its whitespace collapsed, or none.
    #[must_use]
    pub fn description(&self, schema: &Node) -> String {
        let schema = without_null_alternative(schema);
        let description = match schema.get("description").filter(|value| !value.is_null()) {
            Some(description) => Some(description.clone()),
            None => self.resolve(&schema).get("description").cloned(),
        };

        match description {
            Some(Value::String(text)) => php_str::collapse_whitespace(&text),
            _ => String::new(),
        }
    }

    fn has_own_example(&self, schema: &Node) -> bool {
        let resolved = self.resolve(schema);

        resolved.contains_key("example") || resolved.get("examples").is_some_and(|examples| !php_empty(examples))
    }

    fn nested_fields(&self, schema: &Node, path: &str) -> Vec<Field> {
        let resolved = self.resolve(&without_null_alternative(schema));

        match schema_type(&resolved).as_str() {
            "array" if resolved.get("items").is_some_and(is_array) => {
                self.fields(&as_node(resolved.get("items")), &format!("{path}[]."))
            }
            "object" => self.fields(&resolved, &format!("{path}.")),
            _ => Vec::new(),
        }
    }

    fn object_example(&self, schema: &Node) -> Value {
        Value::Object(
            properties(schema)
                .map(|(name, property)| (name.clone(), self.example(&as_node(Some(property)))))
                .collect(),
        )
    }
}

/// An endpoint: its method, its path under the API's base and its operation.
struct Endpoint {
    method: String,
    path: String,
    operation: Node,
}

impl Endpoint {
    /// The path as the pages show it, from the site's root.
    fn full_path(&self) -> String {
        format!("/api/v1{}", self.path)
    }
}

/// A resource group: an OpenAPI tag and the endpoints filed under it.
struct Group {
    name: String,
    slug: String,
    description: String,
    endpoints: Vec<Endpoint>,
}

/// The reference pages of an OpenAPI document.
pub struct ApiReference {
    document: OpenApiDocument,
}

impl ApiReference {
    #[must_use]
    pub fn new(document: OpenApiDocument) -> Self {
        Self { document }
    }

    /// The reference of the API as the committed spec describes it.
    ///
    /// # Errors
    ///
    /// Fails when the spec is not JSON.
    pub fn current() -> laravel::Result<Self> {
        Ok(Self::new(OpenApiDocument::new(serde_json::from_str(OPEN_API_SPEC)?)))
    }

    /// Every page, keyed by its path relative to the documentation root.
    #[must_use]
    pub fn pages(&self) -> IndexMap<String, String> {
        let groups = self.groups();
        let mut pages = IndexMap::from([(INDEX_FILE.to_owned(), self.index_page(&groups))]);

        for (position, group) in groups.iter().enumerate() {
            pages.insert(
                format!("{GROUPS_DIRECTORY}/{}-{}-en.md", (position + 1) * 10, group.slug),
                self.group_page(group),
            );
        }

        pages
    }

    fn index_page(&self, groups: &[Group]) -> String {
        let mut lines = vec![
            "# API reference".to_owned(),
            String::new(),
            format!(
                "Every endpoint of the Whisper Money API, grouped by resource. The base URL is `{BASE_URL}`, and the full OpenAPI spec is at [{BASE_URL}/openapi.json]({BASE_URL}/openapi.json)."
            ),
            String::new(),
            NOTICE.to_owned(),
            String::new(),
            "<!-- title es: Referencia de la API -->".to_owned(),
            String::new(),
            "Read [Authentication](/documentation/api/authentication) first, and [Errors](/documentation/api/errors) for what any endpoint can answer besides its own response.".to_owned(),
            String::new(),
            TOKEN_NOTE.to_owned(),
        ];

        for group in groups {
            lines.extend([
                String::new(),
                format!("## {}", group.name),
                String::new(),
                group.description.clone(),
                String::new(),
                "| Endpoint | What it does |".to_owned(),
                "| --- | --- |".to_owned(),
            ]);
            for endpoint in &group.endpoints {
                lines.push(format!(
                    "| [`{} {}`](/documentation/api/reference/{}#{}) | {} |",
                    endpoint.method,
                    endpoint.full_path(),
                    group.slug,
                    anchor(endpoint),
                    cell(&summary(endpoint)),
                ));
            }
        }

        lines.join("\n") + "\n"
    }

    fn group_page(&self, group: &Group) -> String {
        let mut lines = vec![
            format!("# {}", group.name),
            String::new(),
            group.description.clone(),
            String::new(),
            NOTICE.to_owned(),
            String::new(),
            TOKEN_NOTE.to_owned(),
            String::new(),
            super::TOC_PLACEHOLDER.to_owned(),
        ];

        for endpoint in &group.endpoints {
            lines.push(String::new());
            lines.extend(self.endpoint(endpoint));
        }

        lines.join("\n") + "\n"
    }

    fn endpoint(&self, endpoint: &Endpoint) -> Vec<String> {
        let operation = &endpoint.operation;
        let description = self.document.description(operation);

        let mut lines = vec![
            format!("## {}", summary(endpoint)),
            String::new(),
            format!("`{} {}`", endpoint.method, endpoint.full_path()),
            String::new(),
        ];
        if !description.is_empty() {
            lines.extend([description, String::new()]);
        }
        lines.push(scope(operation).to_owned());
        lines.extend(self.parameters(operation));
        lines.extend(self.request_body(operation));
        lines.extend(self.response(operation));
        lines.extend(self.example_request(endpoint));
        lines.extend(self.example_response(operation));
        lines.extend(self.errors(operation));

        lines
    }

    fn parameters(&self, operation: &Node) -> Vec<String> {
        let parameters: Vec<Node> = operation
            .get("parameters")
            .map(values_of)
            .into_iter()
            .flatten()
            .map(|parameter| self.document.resolve(&as_node(Some(parameter))))
            .collect();
        if parameters.is_empty() {
            return Vec::new();
        }

        let mut lines = vec![
            String::new(),
            "#### Parameters".to_owned(),
            String::new(),
            "| Name | In | Type | Required | Description |".to_owned(),
            "| --- | --- | --- | --- | --- |".to_owned(),
        ];
        for parameter in &parameters {
            lines.push(format!(
                "| `{}` | {} | {} | {} | {} |",
                text_of(parameter.get("name")),
                text_of(parameter.get("in")),
                cell(&self.document.type_label(&as_node(parameter.get("schema")))),
                if parameter.get("required").is_some_and(php_value::bool) {
                    "Yes"
                } else {
                    "No"
                },
                cell(&self.document.description(parameter)),
            ));
        }

        lines
    }

    fn request_body(&self, operation: &Node) -> Vec<String> {
        let Some(schema) = self.json_schema(operation.get("requestBody")) else {
            return Vec::new();
        };

        let mut lines = vec![String::new(), "#### Request body".to_owned(), String::new()];
        lines.extend(fields_table(&self.document.fields(&schema, ""), true));

        lines
    }

    fn response(&self, operation: &Node) -> Vec<String> {
        let (status, response) = self.success_response(operation);
        let Some(schema) = self.json_schema(Some(&Value::Object(response))) else {
            return vec![
                String::new(),
                "#### Response".to_owned(),
                String::new(),
                format!("`{status}` with an empty body."),
            ];
        };

        let mut lines = vec![
            String::new(),
            "#### Response".to_owned(),
            String::new(),
            format!("`{status}`"),
            String::new(),
        ];
        lines.extend(fields_table(&self.document.fields(&schema, ""), false));

        lines
    }

    fn example_request(&self, endpoint: &Endpoint) -> Vec<String> {
        let url = format!("{BASE_URL}{}", self.example_path(endpoint));
        // Quoted once it has a query string, or the shell reads its `&`.
        let url = if url.contains('?') { format!("\"{url}\"") } else { url };
        let method = if endpoint.method == "GET" {
            String::new()
        } else {
            format!(" -X {}", endpoint.method)
        };
        let mut command = vec![
            format!("curl{method} {url}"),
            "-H \"Authorization: Bearer $WHISPER_MONEY_TOKEN\"".to_owned(),
        ];
        if let Some(body) = self.json_schema(endpoint.operation.get("requestBody")) {
            command.push("-H \"Content-Type: application/json\"".to_owned());
            command.push(format!("-d '{}'", json(&self.document.request_example(&body))));
        }

        vec![
            String::new(),
            "#### Example request".to_owned(),
            String::new(),
            "```bash".to_owned(),
            command.join(" \\\n  "),
            "```".to_owned(),
        ]
    }

    fn example_response(&self, operation: &Node) -> Vec<String> {
        let (_, response) = self.success_response(operation);
        let Some(schema) = self.json_schema(Some(&Value::Object(response))) else {
            return Vec::new();
        };

        vec![
            String::new(),
            "#### Example response".to_owned(),
            String::new(),
            "```json".to_owned(),
            json(&self.document.example(&schema)),
            "```".to_owned(),
        ]
    }

    fn errors(&self, operation: &Node) -> Vec<String> {
        let rows: Vec<String> = as_node(operation.get("responses"))
            .iter()
            .filter(|(status, _)| php_int_cast(status) >= 400)
            .map(|(status, response)| {
                let response = self.document.resolve(&as_node(Some(response)));
                format!("| `{status}` | {} |", cell(&self.document.description(&response)))
            })
            .collect();
        if rows.is_empty() {
            return Vec::new();
        }

        let mut lines = vec![
            String::new(),
            "#### Errors".to_owned(),
            String::new(),
            "| Status | When |".to_owned(),
            "| --- | --- |".to_owned(),
        ];
        lines.extend(rows);

        lines
    }

    /// The resource groups in the spec's order, each with its endpoints.
    fn groups(&self) -> Vec<Group> {
        let mut groups: IndexMap<String, Group> = IndexMap::new();

        for tag in self.document.tags() {
            let tag = as_node(Some(tag));
            let name = text_of(tag.get("name"));
            groups.insert(
                name.clone(),
                Group {
                    slug: php_str::slug(&name),
                    description: self.document.description(&tag),
                    name,
                    endpoints: Vec::new(),
                },
            );
        }

        for endpoint in self.endpoints() {
            let tag = endpoint
                .operation
                .get("tags")
                .map(first)
                .and_then(|tag| tag.as_str().map(str::to_owned));
            if let Some(group) = tag.and_then(|tag| groups.get_mut(&tag)) {
                group.endpoints.push(endpoint);
            }
        }

        groups
            .into_values()
            .filter(|group| !group.endpoints.is_empty())
            .collect()
    }

    fn endpoints(&self) -> Vec<Endpoint> {
        self.document
            .paths()
            .iter()
            .flat_map(|(path, operations)| {
                as_node(Some(operations))
                    .into_iter()
                    .map(move |(method, operation)| Endpoint {
                        method: method.to_uppercase(),
                        path: path.clone(),
                        operation: as_node(Some(&operation)),
                    })
            })
            .collect()
    }

    /// The 2xx response an endpoint answers with, and its status.
    fn success_response(&self, operation: &Node) -> (String, Node) {
        as_node(operation.get("responses"))
            .iter()
            .find(|(status, _)| (200..300).contains(&php_int_cast(status)))
            .map_or_else(
                || ("200".to_owned(), Node::new()),
                |(status, response)| (status.clone(), self.document.resolve(&as_node(Some(response)))),
            )
    }

    /// The JSON schema of a request body or response, when it has one.
    fn json_schema(&self, node: Option<&Value>) -> Option<Node> {
        let node = node.filter(|node| is_array(node))?;
        let resolved = self.document.resolve(&as_node(Some(node)));
        let schema = resolved.get("content")?.get("application/json")?.get("schema")?;

        is_array(schema).then(|| as_node(Some(schema)))
    }

    /// The path with each `{parameter}` filled with its example value, and the required query
    /// parameters appended with theirs, so the example request is one that works.
    fn example_path(&self, endpoint: &Endpoint) -> String {
        let mut path = endpoint.path.clone();
        let mut query: IndexMap<String, String> = IndexMap::new();

        for parameter in endpoint
            .operation
            .get("parameters")
            .map(values_of)
            .into_iter()
            .flatten()
        {
            let parameter = self.document.resolve(&as_node(Some(parameter)));
            let name = text_of(parameter.get("name"));
            match parameter.get("in").and_then(Value::as_str) {
                Some("path") => path = path.replace(&format!("{{{name}}}"), &self.parameter_example(&parameter)),
                Some("query") if parameter.get("required") == Some(&Value::Bool(true)) => {
                    query.insert(name, self.parameter_example(&parameter));
                }
                _ => {}
            }
        }

        if query.is_empty() {
            return path;
        }
        let query: Vec<String> = query
            .iter()
            .map(|(name, value)| format!("{}={}", php_str::urlencode(name), php_str::urlencode(value)))
            .collect();

        format!("{path}?{}", query.join("&"))
    }

    /// A parameter's own example, or its schema's.
    fn parameter_example(&self, parameter: &Node) -> String {
        match parameter.get("example").filter(|example| !example.is_null()) {
            Some(example) => php_string(example),
            None => php_string(&self.document.example(&as_node(parameter.get("schema")))),
        }
    }
}

fn scope(operation: &Node) -> &'static str {
    let ability = operation.get("x-token-ability").filter(|ability| !ability.is_null());
    if ability == Some(&Value::String("api:write".to_owned())) {
        "**Scope:** write. A personal token needs `api:write` (a read & write token); an OAuth token needs `api:use`."
    } else {
        "**Scope:** read. A personal token needs `api:read`; an OAuth token needs `api:use`."
    }
}

fn fields_table(fields: &[Field], with_required: bool) -> Vec<String> {
    let mut lines = if with_required {
        vec![
            "| Field | Type | Required | Description |".to_owned(),
            "| --- | --- | --- | --- |".to_owned(),
        ]
    } else {
        vec![
            "| Field | Type | Description |".to_owned(),
            "| --- | --- | --- |".to_owned(),
        ]
    };

    for field in fields {
        let required = match (with_required, field.required) {
            (false, _) => "",
            (true, true) => "Yes | ",
            (true, false) => "No | ",
        };
        lines.push(format!(
            "| `{}` | {} | {required}{} |",
            field.name,
            cell(&field.kind),
            cell(&field.description),
        ));
    }

    lines
}

fn summary(endpoint: &Endpoint) -> String {
    match endpoint.operation.get("summary").and_then(Value::as_str) {
        Some(summary) if !summary.is_empty() => summary.to_owned(),
        _ => format!("{} {}", endpoint.method, endpoint.full_path()),
    }
}

/// The id the Markdown renderer gives the endpoint's heading.
fn anchor(endpoint: &Endpoint) -> String {
    let slug = php_str::slug(&summary(endpoint));
    if slug.is_empty() { "section".to_owned() } else { slug }
}

/// `json_encode($value, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE)` of the
/// value as PHP decoded it.
fn json(value: &Value) -> String {
    php_json::encode_with(
        &php_value::as_php_array(value),
        Flags {
            unescaped_slashes: true,
            unescaped_unicode: true,
            pretty_print: true,
        },
    )
}

/// Table cells cannot carry the pipe that would end them early.
fn cell(value: &str) -> String {
    value.replace('|', "\\|")
}

/// A referenced schema's name, or the type with its format.
fn single_type_label(schema: &Node) -> String {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        return reference.rsplit('/').next().unwrap_or(reference).to_owned();
    }

    let kind = schema_type(schema);
    match schema.get("format").and_then(Value::as_str) {
        Some(format) => format!("{kind} ({format})"),
        None => kind,
    }
}

fn scalar_example(schema: &Node) -> Value {
    if let Some(default) = schema.get("default") {
        return default.clone();
    }
    if let Some(values) = schema
        .get("enum")
        .filter(|values| is_array(values) && !is_empty_array(values))
    {
        return first(values);
    }

    match schema_type(schema).as_str() {
        "integer" | "number" => Value::from(0),
        "boolean" => Value::Bool(true),
        "null" => Value::Null,
        _ => {
            let format = schema.get("format").and_then(Value::as_str).unwrap_or("");
            let example = STRING_EXAMPLES
                .iter()
                .find(|(name, _)| *name == format)
                .map_or("string", |(_, example)| *example);
            Value::String(example.to_owned())
        }
    }
}

/// The schema's type, the non-null one when it lists several.
fn schema_type(schema: &Node) -> String {
    let kind = match schema.get("type").filter(|kind| !kind.is_null()) {
        Some(kind) => kind.clone(),
        None if schema.get("properties").is_some_and(|properties| !properties.is_null()) => Value::from("object"),
        None => Value::from("string"),
    };

    let kind = if is_array(&kind) {
        values_of(&kind)
            .find(|kind| php_string(kind) != "null")
            .cloned()
            .unwrap_or_else(|| Value::from("null"))
    } else {
        kind
    };

    kind.as_str().unwrap_or("string").to_owned()
}

fn is_nullable(schema: &Node) -> bool {
    schema.get("nullable") == Some(&Value::Bool(true))
        || schema
            .get("type")
            .filter(|kind| is_array(kind))
            .is_some_and(|kind| contains_text(kind, "null"))
}

/// `anyOf: [<schema>, {"type": "null"}]`, the way the spec writes a nullable reference, as that
/// schema marked `nullable`. Any other schema is returned as it is.
fn without_null_alternative(schema: &Node) -> Node {
    let alternatives: Vec<&Value> = schema
        .get("anyOf")
        .filter(|alternatives| is_array(alternatives))
        .map(|alternatives| values_of(alternatives).collect())
        .unwrap_or_default();
    let others: Vec<&Value> = alternatives
        .iter()
        .copied()
        .filter(|alternative| !is_array(alternative) || alternative.get("type") != Some(&Value::from("null")))
        .collect();

    if alternatives.len() != 2 || others.len() != 1 || !is_array(others[0]) {
        return schema.clone();
    }

    let mut merged: Node = schema
        .iter()
        .filter(|(key, _)| *key != "anyOf")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for (key, value) in as_node(Some(others[0])) {
        merged.insert(key, value);
    }
    merged.insert("nullable".to_owned(), Value::Bool(true));

    merged
}

/// The properties of an object schema, as `is_array($schema['properties'] ?? null)` reads them.
fn properties(schema: &Node) -> impl Iterator<Item = (&String, &Value)> {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
}

/// `is_array()`: a decoded JSON list or object.
fn is_array(value: &Value) -> bool {
    value.is_array() || value.is_object()
}

fn is_empty_array(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.is_empty(),
        Value::Object(entries) => entries.is_empty(),
        _ => false,
    }
}

/// `empty()`.
fn php_empty(value: &Value) -> bool {
    !php_value::bool(value)
}

/// The values of a list or an object, in order.
fn values_of(value: &Value) -> Box<dyn Iterator<Item = &Value> + '_> {
    match value {
        Value::Array(items) => Box::new(items.iter()),
        Value::Object(entries) => Box::new(entries.values()),
        _ => Box::new(std::iter::empty()),
    }
}

/// `$array[0]`: a list's first item, an object's `0` key, or null.
fn first(value: &Value) -> Value {
    match value {
        Value::Array(items) => items.first().cloned().unwrap_or(Value::Null),
        Value::Object(entries) => entries.get("0").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// `in_array($text, $values, true)`.
fn contains_text(values: &Value, text: &str) -> bool {
    values_of(values).any(|value| value.as_str() == Some(text))
}

/// A node as `is_array($x) ? $x : []` reads it, a list keyed by its positions.
fn as_node(value: Option<&Value>) -> Node {
    match value {
        Some(Value::Object(entries)) => entries.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        _ => Node::new(),
    }
}

/// `Arr::get($array, $key)`: the key itself when the array has it, else its dot-separated path.
fn arr_get<'a>(array: &'a Value, key: &str) -> Option<&'a Value> {
    if let Some(found) = array.as_object().and_then(|entries| entries.get(key)) {
        return Some(found);
    }

    key.split('.').try_fold(array, |node, segment| match node {
        Value::Object(entries) => entries.get(segment),
        Value::Array(items) => segment.parse::<usize>().ok().and_then(|index| items.get(index)),
        _ => None,
    })
}

/// `(string) $value`, an array as `"Array"`.
fn php_string(value: &Value) -> String {
    php_value::string(value).unwrap_or_else(|| "Array".to_owned())
}

/// `text` as `$node['key']` interpolates it into a string.
fn text_of(value: Option<&Value>) -> String {
    value.map(php_string).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn node(value: Value) -> Node {
        as_node(Some(&value))
    }

    #[test]
    fn an_empty_or_numbered_object_is_written_as_php_writes_a_decoded_array() {
        assert_eq!(json(&json!({})), "[]");
        assert_eq!(json(&json!({"0": "a", "1": "b"})), "[\n    \"a\",\n    \"b\"\n]");
        assert_eq!(
            json(&json!({"url": "https://x.y/ñ"})),
            "{\n    \"url\": \"https://x.y/ñ\"\n}"
        );
    }

    #[test]
    fn an_enum_is_labelled_with_its_values_as_php_encodes_them() {
        let document = OpenApiDocument::new(json!({}));

        assert_eq!(
            document.type_label(&node(json!({"type": "string", "enum": ["a/b", "é"]}))),
            "\"a\\/b\" | \"\\u00e9\""
        );
        assert_eq!(
            document.type_label(&node(json!({"type": ["string", "null"], "format": "date"}))),
            "string (date) or null"
        );
        assert_eq!(
            document.type_label(&node(
                json!({"type": "array", "items": {"$ref": "#/components/schemas/Space"}})
            )),
            "array of Space"
        );
    }
}
