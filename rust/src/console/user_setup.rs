//! `user:setup-main`: seeds a user's categories and automation rules from the JSON exports in
//! `.local`.

use std::path::{Path, PathBuf};

use laravel::console::{Console, command};
use laravel::db::col;
use laravel::model::create;
use serde_json::Value;

use crate::console::php_output;
use crate::enums::CategoryType;
use crate::models::concerns::SoftDeletes;
use crate::models::{AutomationRule, Category, User};

/// The JSON files `user:setup-main` imports, in the order they depend on each other.
const IMPORT_ORDER: [&str; 2] = ["categories.json", "automated_rules.json"];

/// Import user data from JSON files in the .local directory (or --path)
// @parity command:user:setup-main
#[command("user:setup-main")]
pub async fn setup_main_user(
    /// The UUID or email of the user
    user: Option<String>,
    /// Directory to read the JSON files from (default: .local in the project root)
    #[arg(long)]
    path: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    php_output::info(console, "Setting up main user data...");
    console.new_line();

    let identifier = match user {
        Some(identifier) => identifier,
        None => console.ask("Enter user UUID or email").await?,
    };
    let Some(user) = find_user(&identifier).await? else {
        php_output::error(console, &format!("User not found: {identifier}"));
        return Ok(1);
    };

    php_output::info(console, &format!("Found user: {} ({})", user.name, user.email));
    console.new_line();

    // PHP's `?:`: an empty path and "0" are both falsy.
    let local_path = match path.filter(|path| !path.is_empty() && path != "0") {
        Some(path) => PathBuf::from(path),
        // Absolute, as PHP's `base_path()` is: the configured base path is relative to `rust/`.
        None => project_root().join(".local"),
    };
    let shown = local_path.to_string_lossy().into_owned();
    if !local_path.is_dir() {
        php_output::warn(console, &format!("Directory not found: {shown}"));
        return Ok(0);
    }

    let files = json_files(&local_path)?;
    if files.is_empty() {
        php_output::warn(console, &format!("No JSON files found in {shown}"));
        return Ok(0);
    }

    php_output::info(console, "Found JSON files to import:");
    for file in &files {
        console.line(format!("  - {file}"));
    }
    console.new_line();

    for file in IMPORT_ORDER {
        let path = local_path.join(file);
        if !path.exists() {
            continue;
        }
        let Some(data) = read_json_file(console, &path, file)? else {
            continue;
        };
        match file {
            "categories.json" => import_categories(console, &user, &data).await?,
            _ => import_automation_rules(console, &user, &data).await?,
        }
    }

    for file in files.iter().filter(|file| !IMPORT_ORDER.contains(&file.as_str())) {
        if read_json_file(console, &local_path.join(file), file)?.is_some() {
            php_output::warn(console, &format!("  ! Skipping {file} (no importer defined)"));
        }
    }

    console.new_line();
    php_output::info(console, "✓ Main user setup completed successfully!");

    Ok(0)
}

/// The project root `base_path()` names, absolute.
pub fn project_root() -> PathBuf {
    let base = &laravel::config().app.base_path;
    std::fs::canonicalize(base).unwrap_or_else(|_| base.clone())
}

/// `findUser()`: by ID when the identifier is shaped like a UUID, by email otherwise.
async fn find_user(identifier: &str) -> laravel::Result<Option<User>> {
    let column = if is_uuid_shaped(identifier) {
        col("id")
    } else {
        col("email")
    };

    User::query()
        .filter(column.eq(identifier) & User::not_deleted())
        .first()
        .await
}

/// PHP's `/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i`, where `$` also
/// matches before a final newline.
fn is_uuid_shaped(identifier: &str) -> bool {
    let identifier = identifier.strip_suffix('\n').unwrap_or(identifier);
    let groups: Vec<&str> = identifier.split('-').collect();

    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(group, length)| group.len() == length && group.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// `File::glob("{$path}/*.json")`: the names, sorted, of the entries ending in `.json` that don't
/// start with a dot.
fn json_files(directory: &Path) -> laravel::Result<Vec<String>> {
    let mut files: Vec<String> = std::fs::read_dir(directory)?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(".json") && !name.starts_with('.'))
        .collect();
    files.sort();

    Ok(files)
}

/// `readJsonFile()`: the decoded file when it holds a JSON array or object, or `None` after
/// saying why it can't be imported.
fn read_json_file(console: &mut Console, path: &Path, file: &str) -> laravel::Result<Option<Value>> {
    php_output::info(console, &format!("Processing {file}..."));

    let bytes = std::fs::read(path)?;
    let data = match serde_json::from_slice::<Value>(&bytes) {
        Ok(data) => data,
        Err(error) => {
            php_output::error(
                console,
                &format!("  ✗ Failed to parse {file}: {}", json_last_error_msg(&bytes, &error)),
            );
            return Ok(None);
        }
    };

    if !(data.is_array() || data.is_object()) {
        php_output::error(console, &format!("  ✗ Invalid data format in {file}"));
        return Ok(None);
    }

    Ok(Some(data))
}

/// PHP's `json_last_error_msg()` for the failures a hand-edited export runs into.
pub(crate) fn json_last_error_msg(bytes: &[u8], error: &serde_json::Error) -> &'static str {
    if std::str::from_utf8(bytes).is_err() {
        "Malformed UTF-8 characters, possibly incorrectly encoded"
    } else if error.to_string().starts_with("control character") {
        "Control character error, possibly incorrectly encoded"
    } else {
        "Syntax error"
    }
}

/// The entries of a decoded JSON array, or the values of a JSON object, as PHP's `foreach` walks
/// an associative array.
fn entries(data: &Value) -> Vec<&Value> {
    match data {
        Value::Array(items) => items.iter().collect(),
        Value::Object(items) => items.values().collect(),
        _ => Vec::new(),
    }
}

/// `$data['key']` on an entry: PHP throws on a missing key, or on an entry that isn't an array.
fn required<'a>(entry: &'a Value, key: &str) -> laravel::Result<&'a Value> {
    entry
        .as_object()
        .and_then(|fields| fields.get(key))
        .ok_or_else(|| laravel::Error::msg(format!("Undefined array key \"{key}\"")))
}

/// `$data['key'] ?? null`.
fn optional<'a>(entry: &'a Value, key: &str) -> Option<&'a Value> {
    entry
        .as_object()
        .and_then(|fields| fields.get(key))
        .filter(|value| !value.is_null())
}

/// A JSON scalar as PHP writes it to a string column: `null` stays null, and strings and whole
/// numbers as they read. Anything else isn't something an export holds.
fn php_string(value: &Value) -> laravel::Result<Option<String>> {
    match value {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.clone())),
        Value::Number(number) if number.is_i64() || number.is_u64() => Ok(Some(number.to_string())),
        other => Err(laravel::Error::msg(format!("Unsupported value in the import: {other}"))),
    }
}

async fn import_categories(console: &mut Console, user: &User, data: &Value) -> laravel::Result<()> {
    let mut imported = 0;

    for entry in entries(data) {
        let name = php_string(required(entry, "name")?)?;
        let icon = php_string(required(entry, "icon")?)?;
        let color = php_string(required(entry, "color")?)?;
        let kind = match optional(entry, "type") {
            Some(Value::String(kind)) => {
                serde_json::from_value::<CategoryType>(Value::String(kind.clone())).map_err(|_| {
                    laravel::Error::msg(format!(
                        "\"{kind}\" is not a valid backing value for enum App\\Enums\\CategoryType"
                    ))
                })?
            }
            Some(other) => {
                return Err(laravel::Error::msg(format!("Unsupported category type: {other}")));
            }
            None => CategoryType::Expense,
        };
        let name = name.ok_or_else(|| laravel::Error::msg("Column 'name' cannot be null"))?;

        // The export's timestamps aren't fillable, so PHP drops them and stamps the row now.
        create!(Category {
            user_id: user.id,
            name: name,
            icon: icon,
            color: color,
            r#type: kind,
        })
        .await?;
        imported += 1;
    }

    php_output::info(console, &format!("  ✓ Imported {imported} categories"));

    Ok(())
}

async fn import_automation_rules(console: &mut Console, user: &User, data: &Value) -> laravel::Result<()> {
    let (mut imported, mut skipped) = (0, 0);

    for entry in entries(data) {
        let category_name = optional(entry, "category").and_then(|category| optional(category, "name"));
        let Some(category_name) = category_name.filter(|name| php_truthy(name)) else {
            let title = php_string(required(entry, "title")?)?.unwrap_or_default();
            php_output::warn(console, &format!("  ! Skipping rule '{title}' - no category name"));
            skipped += 1;
            continue;
        };
        let category_name = php_string(category_name)?.unwrap_or_default();

        let category = Category::query()
            .filter(Category::user_id.eq(user.id) & Category::name.eq(&category_name) & Category::not_deleted())
            .first()
            .await?;
        let Some(category) = category else {
            let title = php_string(required(entry, "title")?)?.unwrap_or_default();
            php_output::warn(
                console,
                &format!("  ! Skipping rule '{title}' - category '{category_name}' not found"),
            );
            skipped += 1;
            continue;
        };

        let title = php_string(required(entry, "title")?)?
            .ok_or_else(|| laravel::Error::msg("Column 'title' cannot be null"))?;
        let priority = priority(required(entry, "priority")?)?;
        // The `array` cast encodes any value but null, which the column refuses.
        let rules_json = match required(entry, "rules_json")? {
            Value::Null => return Err(laravel::Error::msg("Column 'rules_json' cannot be null")),
            rules => php_array_round_trip(rules),
        };
        let action_note = optional(entry, "action_note").map(php_string).transpose()?.flatten();

        create!(AutomationRule {
            user_id: user.id,
            title: title,
            priority: priority,
            rules_json: rules_json,
            action_category_id: category.id,
            action_note: action_note,
        })
        .await?;
        imported += 1;
    }

    let skipped_note = if skipped > 0 {
        format!(" ({skipped} skipped)")
    } else {
        String::new()
    };
    php_output::info(
        console,
        &format!("  ✓ Imported {imported} automation rules{skipped_note}"),
    );

    Ok(())
}

/// A value as `json_encode(json_decode($json, true))` gives it back: every object was decoded to
/// an array, so an empty one or one keyed `0`, `1`… in order comes back as a list.
fn php_array_round_trip(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(php_array_round_trip).collect()),
        Value::Object(fields) => {
            let is_list = fields.keys().enumerate().all(|(index, key)| *key == index.to_string());
            let values = fields.values().map(php_array_round_trip);
            if is_list {
                Value::Array(values.collect())
            } else {
                Value::Object(fields.keys().cloned().zip(values).collect())
            }
        }
        scalar => scalar.clone(),
    }
}

/// The priority as MySQL takes it into an `int` column: a whole number, or a string holding one.
fn priority(value: &Value) -> laravel::Result<i32> {
    let parsed = match value {
        Value::Number(number) => number.as_i64(),
        Value::String(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    };

    parsed
        .and_then(|priority| i32::try_from(priority).ok())
        .ok_or_else(|| laravel::Error::msg(format!("Incorrect integer value for 'priority': {value}")))
}

/// PHP's truthiness of a decoded JSON value: `!$value`.
fn php_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};

    use super::*;

    #[test]
    fn recognizes_identifiers_shaped_like_a_uuid_as_php_does() {
        for (identifier, shaped) in [
            ("9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d", true),
            ("9B1DEB4D-3B7D-4BAD-9BDD-2B0D7B3DCB6D", true),
            ("9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d\n", true),
            ("9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6", false),
            ("9b1deb4d3b7d4bad9bdd2b0d7b3dcb6d", false),
            ("g b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d", false),
            ("jane@example.com", false),
        ] {
            assert_eq!(is_uuid_shaped(identifier), shaped, "{identifier:?}");
        }
    }

    #[test]
    fn gives_objects_back_as_php_encodes_its_decoded_arrays() {
        for (decoded, encoded) in [
            (json!({}), json!([])),
            (json!({ "0": "a", "1": { "x": {} } }), json!(["a", { "x": [] }])),
            (json!({ "1": "a", "0": "b" }), json!({ "1": "a", "0": "b" })),
            (
                json!({ "in": ["X", { "var": "d" }] }),
                json!({ "in": ["X", { "var": "d" }] }),
            ),
            (json!("str"), json!("str")),
        ] {
            assert_eq!(php_array_round_trip(&decoded), encoded, "{decoded}");
        }
    }

    #[test]
    fn walks_a_json_object_as_php_walks_an_associative_array() {
        let mut fields = Map::new();
        fields.insert("b".into(), Value::from(1));
        fields.insert("a".into(), Value::from(2));

        assert_eq!(entries(&Value::Object(fields)), [&Value::from(1), &Value::from(2)]);
    }
}
