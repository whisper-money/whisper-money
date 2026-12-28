//! `AdminController::commands()` and `run()`: a curated list of console commands the admin may run
//! from the browser, with free-text arguments for the ones that take them.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::time::Instant;

use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::Process;
use laravel::validation::{Rule, Rules, ValidatesRequest};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::http::redirects::back;
use crate::models::model_date::iso8601;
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
            ("banking:repair-daily-balances", true),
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

/// Starts the command, given as arguments, with PHP's `set_time_limit(60)`: seconds of processor time,
/// so the ones it spends waiting for the database or a provider don't count. What it prints comes in
/// one stream, in the order it printed it.
const RUN: &str = r#"ulimit -t 60; exec "$@" 2>&1"#;

/// What a command killed by that limit, or by anything else, says last.
const KILLED: &str = "\nThe command was killed before it finished. It may use at most 60 seconds of processor time.\n";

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
// @parity route:POST /admin/run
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

/// Runs the command as another process of this app. PHP runs it in the request's own process, but a
/// command here owns its arguments, exit code and output as a process does.
async fn execute(line: &str) -> laravel::Result<(i32, String)> {
    let started = std::env::current_exe().map(|program| {
        let command = ["sh", "-c", RUN, "sh"].map(OsString::from);
        let arguments = tokenize(line).into_iter().map(OsString::from_vec);
        Process::new(command.into_iter().chain([program.into_os_string()]).chain(arguments))
            // Its log lines share the stream with what it prints; as JSON they can be told apart.
            .env("LOG_FORMAT", "json")
            .forever()
    });
    let finished = match started {
        Ok(process) => process.run().await,
        Err(error) => Err(error.into()),
    };

    Ok(match finished {
        Ok(result) => {
            let (mut printed, logged) = without_log_lines(&result.output());
            eprint!("{logged}");
            if result.exit_code().is_none() {
                printed.push_str(KILLED);
            }
            let exit_code = result.exit_code().unwrap_or(1);
            // The only trace of a run whose admin left the page before it ended.
            tracing::info!(command = line, exit_code, "an admin command ran");

            (exit_code, printed)
        }
        Err(error) => {
            tracing::warn!(command = line, %error, "an admin command run failed");
            (1, format!("{error}\n"))
        }
    })
}

/// What a command printed and, apart, the lines it logged, which go to this process's log as PHP's do.
fn without_log_lines(output: &str) -> (String, String) {
    output.split_inclusive('\n').partition(|line| !is_log_line(line))
}

fn is_log_line(line: &str) -> bool {
    line.starts_with('{')
        && serde_json::from_str::<Map<String, Value>>(line)
            .is_ok_and(|line| ["time", "level", "target"].iter().all(|key| line.contains_key(*key)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_runs_with_limited_processor_time_and_prints_to_one_stream_in_order() {
        let limit = || {
            let ran = std::process::Command::new("sh").args(["-c", "ulimit -t"]).output();
            ran.expect("sh runs").stdout
        };
        let before = limit();
        let printing = "echo one; echo two >&2; echo three; ulimit -t; exit 3";
        let ran = std::process::Command::new("sh")
            .args(["-c", RUN, "sh", "sh", "-c", printing])
            .output()
            .expect("sh runs");

        assert_eq!(String::from_utf8_lossy(&ran.stdout), "one\ntwo\nthree\n60\n");
        assert!(ran.stderr.is_empty());
        assert_eq!(ran.status.code(), Some(3));
        // This process, which serves every request, isn't under the limit.
        assert_eq!(limit(), before);
    }

    #[test]
    fn log_lines_are_told_apart_from_what_the_command_prints() {
        let log = "{\"time\":\"2026-12-23T22:37:52Z\",\"level\":\"info\",\"message\":\"Mail logged\",\"target\":\"laravel::mail\"}\n";
        let output = format!("Building…\n{log}{{\"banks\":3}}\n{{ not JSON\n\nDone");

        assert_eq!(
            without_log_lines(&output),
            (
                "Building…\n{\"banks\":3}\n{ not JSON\n\nDone".to_owned(),
                log.to_owned()
            )
        );
    }

    #[test]
    fn every_line_is_found_with_whether_it_takes_arguments() {
        assert_eq!(takes_arguments("demo:reset"), Some(false));
        assert_eq!(takes_arguments("user:delete"), Some(true));
        assert_eq!(takes_arguments("migrate:fresh"), None);
    }
}
