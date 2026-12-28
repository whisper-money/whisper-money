//! `App\Services\Widgets\WidgetCompiler`, ported from `tests/Feature/Widgets/WidgetCompilerTest.php`.
//! What the validator says comes from `fixtures/widget-compiler.json`, which ran the real Bun
//! for PHP; the compiler that breaks is a real process, one of `fixtures/stub-bun/`.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::support::logs::Logs;
use crate::support::{bun, widget_sources};
use app::services::widgets::compiler::{Compilation, compile};
use laravel::process;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SOURCE: &str = "export default function W() { return <div />; }";

fn stub_bun(name: &str) -> String {
    format!("{}/tests/fixtures/stub-bun/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn with_a_slow_bun() -> Application {
    app::testing::configure()
        .with_env("WIDGETS_BUN_BINARY", stub_bun("slow"))
        .with_env("WIDGETS_COMPILE_TIMEOUT", "1")
        .create()
}

fn with_a_crashing_bun() -> Application {
    app::testing::configure()
        .with_env("WIDGETS_BUN_BINARY", stub_bun("crashing"))
        .create()
}

fn with_a_bun_of_another_shape() -> Application {
    app::testing::configure()
        .with_env("WIDGETS_BUN_BINARY", stub_bun("unexpected-output"))
        .create()
}

/// The compilation as the fixture keeps PHP's.
async fn compiled(source: &Value) -> Value {
    let compilation = compile(source["source"].as_str().expect("a source")).await;
    let errors: Vec<Value> = compilation
        .errors
        .iter()
        .map(|error| json!({ "line": error.line, "column": error.column, "message": error.message }))
        .collect();

    json!({ "js": compilation.js, "errors": errors })
}

fn recorded_compilation(source: &Value) -> Value {
    let errors: Vec<Value> = source["errors"]
        .as_array()
        .expect("errors")
        .iter()
        .map(|error| json!({ "line": error["line"], "column": error["column"], "message": error["message"] }))
        .collect();

    json!({ "js": source["js"], "errors": errors })
}

fn assert_an_error_on_our_side(compilation: &Compilation) {
    assert_eq!(compilation.js, None);
    assert_eq!(compilation.errors.len(), 1);
    assert_eq!(
        compilation.errors[0].message,
        "The widget could not be compiled because of an error on our side. Try again in a moment."
    );
}

#[laravel::test]
async fn a_valid_widget_compiles_into_a_module_that_only_imports_the_widget_externals(_app: Application) {
    let recorded = widget_sources();
    let bun = process::fake().with("*", bun(&recorded["compiled"]));

    let compilation = compiled(&recorded["sources"]["valid"]).await;

    let ran = bun.ran();
    let arguments = ran[0].arguments();
    assert_eq!((ran.len(), arguments.len()), (1, 1), "{arguments:?}");
    let script = Path::new(&arguments[0]);
    assert!(
        script.ends_with("scripts/widgets/compile-widget.ts") && script.is_file(),
        "{script:?}"
    );
    assert_eq!(compilation, recorded_compilation(&recorded["sources"]["valid"]));
    assert_eq!(compilation["errors"], json!([]));
    let js = compilation["js"].as_str().expect("a module");
    assert!(js.contains("export{"));
    let imports = regex::Regex::new(r#"from\s*"([^"]+)""#).expect("a pattern");
    let imported: Vec<&str> = imports
        .captures_iter(js)
        .map(|found| found.get(1).expect("a module").as_str())
        .collect();
    assert!(!imported.is_empty());
    for module in imported {
        assert!(
            [
                "react",
                "react/jsx-runtime",
                "recharts",
                "lucide-react",
                "@whisper-money/widget-sdk"
            ]
            .contains(&module),
            "{module}"
        );
    }
}

#[laravel::test]
async fn an_invalid_widget_gets_each_error_with_its_position_and_what_to_use_instead(_app: Application) {
    let recorded = widget_sources();
    let _bun = process::fake().with("*", bun(&recorded["compiled"]));

    let compilation = compiled(&recorded["sources"]["invalid"]).await;

    assert_eq!(compilation, recorded_compilation(&recorded["sources"]["invalid"]));
    assert_eq!(compilation["js"], Value::Null);
    assert_eq!(compilation["errors"].as_array().map(Vec::len), Some(2));
    assert_eq!(compilation["errors"][0]["line"], 2);
    assert_eq!(compilation["errors"][1]["line"], 4);
    assert!(
        compilation["errors"][1]["message"]
            .as_str()
            .is_some_and(|message| message.contains("Native tags: div, span"))
    );
}

#[laravel::test]
async fn deeply_nested_widgets_are_too_complex_instead_of_a_crash(_app: Application) {
    let logs = Logs::capture();
    let recorded = widget_sources();
    let _bun = process::fake().with("*", bun(&recorded["compiled"]));

    for name in ["nested JSX", "nested parentheses", "long operator chain"] {
        let source = &recorded["sources"][format!("complex: {name}")];
        let compilation = compiled(source).await;

        assert_eq!(compilation, recorded_compilation(source), "{name}");
        assert_eq!(compilation["js"], Value::Null, "{name}");
        assert!(
            compilation["errors"][0]["message"]
                .as_str()
                .is_some_and(|message| message.starts_with("The widget nests too deeply")),
            "{name}"
        );
    }
    assert!(logs.reported().is_empty());
}

#[laravel::test(app = with_a_slow_bun)]
async fn a_compile_that_outlives_its_timeout_is_given_up_on(_app: Application) {
    let started_at = Instant::now();

    let compilation = compile(SOURCE).await;

    assert!(started_at.elapsed() < Duration::from_secs(5));
    assert_eq!(compilation.js, None);
    assert_eq!(
        compilation.errors[0].message,
        "Compiling the widget took longer than 1s. Simplify the component and try again."
    );
}

#[laravel::test(app = with_a_crashing_bun)]
async fn a_crashed_compiler_is_reported_without_leaking_its_output(_app: Application) {
    let logs = Logs::capture();

    let compilation = compile(SOURCE).await;

    assert_an_error_on_our_side(&compilation);
    let reported = logs.reported();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert_eq!(
        reported[0].field("message"),
        Some("Widget compiler crashed: exit code 3")
    );
    assert!(!format!("{reported:?}").contains("boom"), "{reported:?}");
}

#[laravel::test(app = with_a_bun_of_another_shape)]
async fn output_that_is_not_a_compile_result_is_a_crash(_app: Application) {
    let logs = Logs::capture();

    let compilation = compile(SOURCE).await;

    assert_an_error_on_our_side(&compilation);
    let reported = logs.reported();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert_eq!(
        reported[0].field("message"),
        Some("Widget compiler crashed: unexpected output shape")
    );
}
