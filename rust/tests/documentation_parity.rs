//! Documentation pages against PHP: the Markdown `fixtures/documentation-by-php.php` rendered
//! through `DocumentationMarkdown` (the page's HTML and headings, and the Markdown agents read),
//! rendered again here.

use std::path::Path;

use app::services::documentation::markdown;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/documentation-by-php.json");

#[test]
fn pages_render_as_php_renders_them() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let public = repository.join("public");
    let diagrams = repository.join("resources/docs/diagrams");
    let cases: Vec<Value> = serde_json::from_str(FIXTURE).expect("the fixture");
    let mut mismatches = Vec::new();

    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let source = case["markdown"].as_str().unwrap();
        let rendered = markdown::render(source, &[2, 3], &public, &diagrams);
        let ours = json!({
            "html": rendered.html,
            "headings": rendered.headings,
            "agents": markdown::for_agents(source, "https://whisper.money"),
        });
        for field in ["html", "headings", "agents"] {
            if ours[field] != case[field] {
                mismatches.push(format!(
                    "{name} {field}:\n--- php\n{}\n--- rust\n{}",
                    text(&case[field]),
                    text(&ours[field])
                ));
            }
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} cases differ:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.join("\n\n")
    );
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| serde_json::to_string_pretty(value).unwrap(), ToOwned::to_owned)
}
