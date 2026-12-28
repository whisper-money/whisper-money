//! `App\Services\Widgets\WidgetCompiler`: validates a widget's TSX and compiles it to the ES module
//! the dashboard loads, with Bun (`scripts/widgets/compile-widget.ts`), the same script the PHP app
//! runs. The script reads `{"source"}` on stdin and writes `{ok, js, errors, timings}`.

use laravel::prelude::*;
use laravel::process::{Process, ProcessTimedOut};
use serde_json::{Value, json};

use crate::config::widgets::Widgets;
use crate::support::json_encoding;

const SCRIPT: &str = "scripts/widgets/compile-widget.ts";

/// One problem the compiler found, where it is in the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompileError {
    pub line: i64,
    pub column: i64,
    pub message: String,
}

/// What came out: the module, or why there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compilation {
    pub js: Option<String>,
    pub errors: Vec<CompileError>,
}

impl Compilation {
    fn failed(message: &str) -> Self {
        Self {
            js: None,
            errors: vec![CompileError {
                line: 1,
                column: 1,
                message: message.to_owned(),
            }],
        }
    }
}

/// Compiles `source` (`compile()`). A crash, a timeout or output it can't read comes back as one
/// error the agent can act on, never as a failure of the request.
pub async fn compile(source: &str) -> Compilation {
    let config = laravel::config().section::<Widgets>().clone();
    let base = laravel::config().app.base_path.clone();
    let script = base.join(SCRIPT);
    let script = std::fs::canonicalize(&script).unwrap_or(script);
    let result = Process::new([config.bun_binary, script.to_string_lossy().into_owned()])
        .path(base)
        .timeout(config.compile_timeout.seconds())
        .input(json_encoding::encode(&json!({ "source": source })))
        .run()
        .await;

    let result = match result {
        Ok(result) => result,
        Err(error) if error.downcast_ref::<ProcessTimedOut>().is_some() => {
            return Compilation::failed(&format!(
                "Compiling the widget took longer than {}s. Simplify the component and try again.",
                config.compile_timeout
            ));
        }
        Err(error) => return crashed(&error.to_string()),
    };
    if !result.successful() {
        // stderr is left out on purpose: Bun prints the widget source with its stack traces, and
        // user code does not belong in error reports.
        return crashed(
            &result
                .exit_code()
                .map_or_else(|| "killed by a signal".to_owned(), |code| format!("exit code {code}")),
        );
    }

    parse(&result.output())
}

fn parse(output: &str) -> Compilation {
    let payload: Value = match serde_json::from_str(output) {
        Ok(payload) => payload,
        Err(error) => return crashed(&format!("unreadable output: {error}")),
    };
    let (Some(_), Some(errors)) = (payload["ok"].as_bool(), payload["errors"].as_array()) else {
        return crashed("unexpected output shape");
    };

    Compilation {
        js: payload["js"].as_str().map(str::to_owned),
        errors: errors
            .iter()
            .map(|error| CompileError {
                line: error["line"].as_i64().unwrap_or(1),
                column: error["column"].as_i64().unwrap_or(1),
                message: error["message"].as_str().unwrap_or_default().to_owned(),
            })
            .collect(),
    }
}

/// The compiler itself broke, not the widget: reported to us, and nothing the agent could act on.
fn crashed(reason: &str) -> Compilation {
    laravel::report(laravel::Error::msg(format!("Widget compiler crashed: {reason}")));

    Compilation::failed("The widget could not be compiled because of an error on our side. Try again in a moment.")
}
