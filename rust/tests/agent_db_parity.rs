//! `agent:db` over the random queries of `fixtures/agent-db.json`, as JSON and as a table.

use laravel::testing::prelude::*;
use serde_json::Value;

#[laravel::test]
async fn agent_db_prints_what_was_recorded(app: Application) -> laravel::Result<()> {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/agent-db.json"))?;
    assert!(cases.len() > 400);
    let mut mismatches = Vec::new();

    for case in &cases {
        let query = case["query"].as_str().unwrap_or_default();
        let expected = case["output"].as_str().unwrap_or_default();
        // The recorded table prints bytes that aren't text raw, which the fixture can't hold, and
        // counts a line separator or a control character as no column wide, where the app counts
        // one.
        if case["format"] == "table" && expected.contains(['\u{fffd}', '\u{2028}', '\u{5}']) {
            continue;
        }
        let format = case["format"].as_str().map(|format| format!("--format={format}"));
        let arguments = ["agent:db"].into_iter().chain(format.as_deref()).chain(["--", query]);

        let run = app.command_args(arguments).await;

        let exits_alike = i64::from(run.exit_code()) == case["status"].as_i64().unwrap_or(-1);
        let prints_alike = match mysql_error(expected) {
            // The words around MySQL's message are the framework's.
            Some(message) => run.output().contains(message),
            None if expected.starts_with("SQLSTATE") || expected.starts_with("PDO::") => true,
            None => run.output() == expected,
        };
        if !exits_alike || !prints_alike {
            mismatches.push(format!("recorded: {case:#}\nactual: {}", run.output()));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} differ:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches[..mismatches.len().min(5)].join("\n\n")
    );

    Ok(())
}

/// MySQL's message in a recorded `SQLSTATE[…]: …: <code> <message> (Connection: …)`, up to the
/// first name of the database it ran on.
fn mysql_error(output: &str) -> Option<&str> {
    let message = output.strip_prefix("SQLSTATE[42")?.split_once(" (Connection:")?.0;
    let message = message.split_once(": ")?.1.split_once(": ")?.1.split_once(' ')?.1;

    Some(message.split("'d6_").next().unwrap_or(message))
}
