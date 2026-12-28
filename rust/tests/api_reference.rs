//! The API reference pages and `api:docs`, ported from the PHP app's
//! `tests/Feature/Api/V1/ApiReferenceTest.php`.

use std::fs;
use std::path::Path;

use app::services::documentation::api_reference::{ApiReference, Field, GROUPS_DIRECTORY, OpenApiDocument};
use laravel::testing::prelude::*;
use serde_json::Value;

/// Every file under `directory`, by its path relative to it.
fn files(directory: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(
                files(&path)
                    .into_iter()
                    .map(|file| format!("{}/{file}", entry.file_name().to_string_lossy())),
            );
        } else {
            found.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    found
}

#[laravel::test]
async fn the_committed_api_reference_is_what_the_spec_generates(app: Application) -> laravel::Result<()> {
    let root = app.config().app.base_path.join("resources/docs/documentation");
    let pages = ApiReference::current()?.pages();

    let mut committed: Vec<String> = files(&root.join(GROUPS_DIRECTORY))
        .into_iter()
        .map(|file| format!("{GROUPS_DIRECTORY}/{file}"))
        .chain([format!("{GROUPS_DIRECTORY}-en.md")])
        .collect();
    committed.sort();
    let mut generated: Vec<String> = pages.keys().cloned().collect();
    generated.sort();
    assert_eq!(
        committed, generated,
        "the API reference is out of date: run `cargo run -- api:docs` in rust/"
    );

    for (path, contents) in &pages {
        assert_eq!(&fs::read_to_string(root.join(path))?, contents, "{path} differs");
    }

    Ok(())
}

#[test]
fn an_example_request_shows_the_required_fields_and_those_with_an_example_of_their_own() {
    let body = OpenApiDocument::new(json!({})).request_example(&object(json!({
        "type": "object",
        "required": ["name"],
        "properties": {
            "name": {"type": "string", "examples": ["Main checking"]},
            "type": {"type": "string"},
            "balance": {"type": "integer", "example": 125_000},
            "credit_limit": {"type": "integer"},
        },
    })));

    assert_eq!(body, json!({"name": "Main checking", "balance": 125_000}));
}

#[test]
fn a_nullable_reference_reads_as_the_object_it_points_at_or_null() {
    let document = OpenApiDocument::new(json!({"components": {"schemas": {"Period": {
        "type": "object",
        "properties": {"start_date": {"type": "string", "format": "date", "example": "2026-10-01"}},
    }}}}));
    let schema = object(json!({"type": "object", "properties": {"current_period": {"anyOf": [
        {"description": "The period in progress.", "$ref": "#/components/schemas/Period"},
        {"type": "null"},
    ]}}}));

    assert_eq!(
        document.fields(&schema, ""),
        [
            Field {
                name: "current_period".to_owned(),
                kind: "Period or null".to_owned(),
                required: false,
                description: "The period in progress.".to_owned(),
            },
            Field {
                name: "current_period.start_date".to_owned(),
                kind: "string (date)".to_owned(),
                required: false,
                description: String::new(),
            },
        ]
    );
    assert_eq!(
        document.example(&schema),
        json!({"current_period": {"start_date": "2026-10-01"}})
    );
}

fn object(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

#[cfg(feature = "test-hooks")]
#[laravel::test]
async fn api_docs_writes_the_pages_and_drops_a_group_that_no_longer_exists(app: Application) -> laravel::Result<()> {
    let root = std::env::temp_dir().join(format!("api-docs-{}", laravel::str::uuid()));
    let groups = root.join(GROUPS_DIRECTORY);
    fs::create_dir_all(&groups)?;
    fs::write(groups.join("90-gone-en.md"), "# Gone")?;
    app.post("/_test/config")
        .json(json!({ "documentation.root": root.to_string_lossy() }))
        .await
        .assert_ok();

    app.command("api:docs")
        .await
        .assert_successful()
        .assert_output_contains("Wrote 60-integrations/20-api/80-reference/10-spaces-en.md");

    assert!(!groups.join("90-gone-en.md").exists());
    assert!(
        fs::read_to_string(root.join(format!("{GROUPS_DIRECTORY}-en.md")))?
            .contains("[`GET /api/v1/spaces`](/documentation/api/reference/spaces#list-spaces)")
    );
    let spaces = fs::read_to_string(groups.join("10-spaces-en.md"))?;
    for expected in [
        "## List spaces",
        "`GET /api/v1/spaces`",
        "**Scope:** read.",
        "| `data[].id` | string (uuid) |",
        "curl https://whisper.money/api/v1/spaces",
        "\"name\": \"Personal\"",
        "| `429` |",
    ] {
        assert!(spaces.contains(expected), "missing {expected}");
    }

    fs::remove_dir_all(&root)?;
    Ok(())
}
