//! `AdminController::commands()` and `run()`: a curated list of console commands the admin may run
//! from the browser, with free-text arguments for the ones that take them.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::time::Instant;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::{Process, ProcessTimedOut};
use laravel::validation::{Rule, Rules, ValidatesRequest};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::http::redirects::back;
use crate::models::php_date::iso8601;
use crate::support::string_input::tokenize;

/// The commands by group, each with whether it takes arguments: `AdminController::COMMANDS`, in
/// its order.
const COMMANDS: &[(&str, &[(&str, bool)])] = &[
    (
        "Diagnostics",
        &[
            ("banking:health", true),
            ("banks:check-logos", false),
            ("stats:daily-report --no-discord", false),
            ("stats:ai-cohort-report --no-discord", true),
            ("stats:mcp-usage", true),
            ("stats:stuck-cohort-report --no-discord", false),
            ("stats:subscription-funnel --no-discord", true),
        ],
    ),
    (
        "Maintenance",
        &[
            ("budgets:generate-periods", false),
            ("resend:sync", false),
            // No arguments: `--email=` points the reseed at any account it names and force-deletes
            // that account's real data first.
            ("demo:reset", false),
            ("email:monthly-summary-preview", true),
        ],
    ),
    ("Feature flags", &[("feature:enable", true), ("feature:disable", true)]),
    (
        "Bank notices",
        &[
            ("banking:notify-connect-failure", true),
            ("banking:notify-outage", true),
            ("banking:notify-users", true),
        ],
    ),
    ("Users", &[("user:delete", true), ("ai:delete-consent", true)]),
];

/// How long a run may take. PHP's `set_time_limit()` kills the request outright; here the command
/// is stopped and what it printed comes back as a failed run.
const RUN_TIMEOUT_SECONDS: i64 = 60;

/// What the free-text arguments may be made of: `RunAdminCommandRequest::ARGUMENTS_PATTERN`. They
/// are split as Symfony's `StringInput` splits them ([`tokenize`]), never by a shell.
const ARGUMENTS_PATTERN: &str = r#"^[\w \-=@.:/+%\\"',]*$"#;

/// Every allowed command line with whether it takes arguments: `allowedCommands()`.
fn allowed() -> impl Iterator<Item = (&'static str, bool)> {
    COMMANDS.iter().flat_map(|(_, commands)| commands.iter().copied())
}

/// Whether the allowed command line takes arguments, or `None` when it isn't allowed.
fn takes_arguments(line: &str) -> Option<bool> {
    allowed().find(|(allowed, _)| *allowed == line).map(|(_, takes)| takes)
}

/// `RunAdminCommandRequest`. The route is already behind the admin gate.
// @parity form-request:App\Http\Requests\RunAdminCommandRequest
#[laravel::input]
pub struct RunCommand {
    command: Option<Value>,
    arguments: Option<Value>,
}

impl ValidatesRequest for RunCommand {
    async fn authorize(_request: &Request) -> laravel::Result<bool> {
        Ok(true)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let lines = COMMANDS
            .iter()
            .flat_map(|(_, commands)| commands.iter().map(|(line, _)| *line));
        let takes = self
            .command
            .as_ref()
            .and_then(Value::as_str)
            .and_then(takes_arguments)
            .unwrap_or(false);

        let mut arguments = Vec::new();
        if !takes {
            arguments.push(Rule::prohibited().message("This command does not take arguments."));
        }
        arguments.extend([
            Rule::string(),
            Rule::max_length(200),
            Rule::regex(ARGUMENTS_PATTERN)
                .map_err(|error| laravel::Error::msg(error.to_string()))?
                .message("Arguments may only contain letters, digits, quotes and - = @ . : / + % \\ , _"),
        ]);

        Ok(rules
            .field("command", [Rule::required(), Rule::string(), Rule::one_of(lines)])
            .field("arguments", arguments))
    }
}

impl RunCommand {
    fn command(&self) -> Option<&str> {
        self.command.as_ref().and_then(Value::as_str)
    }

    fn arguments(&self) -> Option<&str> {
        self.arguments.as_ref().and_then(Value::as_str)
    }
}

/// The last run's result, flashed by [`run`]: `commandResult`.
#[derive(Serialize)]
struct CommandResult {
    command: String,
    exit_code: i32,
    output: String,
    duration_ms: u64,
    ran_at: String,
}

// @parity route:GET /admin/commands
// @parity inertia:admin/commands
pub async fn index(session: Session) -> laravel::Result<Page> {
    let commands = COMMANDS
        .iter()
        .map(|(group, commands)| {
            let lines = commands
                .iter()
                .map(|(line, takes)| ((*line).to_owned(), Value::Bool(*takes)))
                .collect::<Map<_, _>>();
            ((*group).to_owned(), Value::Object(lines))
        })
        .collect::<Map<_, _>>();

    Ok(inertia::render(
        "admin/commands",
        props! {
            commands => commands,
            result => session.get::<Value>("commandResult"),
        },
    ))
}

/// Runs the line as its own process of this app, with `--no-interaction` so a prompt takes its
/// default rather than waiting for an answer nobody can give.
///
/// Partial: only the commands the Rust app has run; the others answer that they are not defined.
// @parity route:POST /admin/run partial
pub async fn run(request: Request) -> laravel::Result<Redirect> {
    let form = request.validate::<RunCommand>().await?;
    // `array_filter()` drops every falsy part, `"0"` included.
    let line = [form.command(), form.arguments(), Some("--no-interaction")]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty() && *part != "0")
        .collect::<Vec<_>>()
        .join(" ");

    let started = Instant::now();
    let (exit_code, output) = execute(&line).await?;
    let result = CommandResult {
        command: line,
        exit_code,
        output,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        ran_at: iso8601(laravel::now().timestamp()),
    };

    Ok(back(&request).with("commandResult", serde_json::to_value(result)?))
}

/// The exit code and everything the command printed, standard output first. A command that can't
/// start or runs out of time is a failed run with the reason as its last line, as PHP reports a
/// command that throws. The arguments go over as bytes, as PHP's console gets them.
async fn execute(line: &str) -> laravel::Result<(i32, String)> {
    let started = std::env::current_exe().map(|program| {
        let arguments = tokenize(line).into_iter().map(OsString::from_vec);
        Process::new(std::iter::once(program.into_os_string()).chain(arguments)).timeout(RUN_TIMEOUT_SECONDS.seconds())
    });
    let finished = match started {
        Ok(process) => process.run().await,
        Err(error) => Err(error.into()),
    };

    Ok(match finished {
        Ok(result) => (
            result.exit_code().unwrap_or(1),
            format!("{}{}", result.output(), result.error_output()),
        ),
        Err(error) => {
            tracing::warn!(command = line, %error, "an admin command run failed");
            let printed = error
                .downcast_ref::<ProcessTimedOut>()
                .map(|timed_out| format!("{}{}", timed_out.result().output(), timed_out.result().error_output()))
                .unwrap_or_default();
            (1, format!("{printed}{error}\n"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_is_found_with_whether_it_takes_arguments() {
        assert_eq!(takes_arguments("demo:reset"), Some(false));
        assert_eq!(takes_arguments("user:delete"), Some(true));
        assert_eq!(takes_arguments("migrate:fresh"), None);
    }
}
