//! `App\Console\Commands\ForecastBacktest`.

use laravel::console::{Console, command};
use laravel::db;

use crate::console::php_output;
use crate::services::forecast::backtest::observer;
use crate::services::forecast::backtest::report::Report;
use crate::services::forecast::backtest::run::{self, Options, Run};
use crate::services::forecast::backtest::{percent, ratio, series};

/// Measures how good the forecast is: for the most active, well-kept users, it builds the forecast
/// as of the first day of past months, from what was known then, and compares it with what
/// happened 1, 3 and 6 months later, next to two baselines (a flat balance and the 3-month
/// average net flow). It only reads, so it can run against production, and prints aggregate
/// figures only: a row with fewer than `--min-count` observations is left out.
// @parity command:forecast:backtest partial
// Missing: the cache stays on the configured store (the framework can't swap it at runtime: the
// queue and mail are faked in memory). The progress bar is drawn on stderr.
#[command("forecast:backtest")]
pub async fn backtest_forecast(
    /// The database connection to read; the default one when left out
    #[arg(long)]
    connection: Option<String>,
    /// How many cut-offs each horizon is measured over
    #[arg(long)]
    cutoffs: Option<i32>,
    /// The share (%) of the last 3 months' money a user must have in a category
    #[arg(long)]
    min_categorised: Option<f64>,
    /// With fewer eligible users than this, only the counts are printed
    #[arg(long)]
    min_users: Option<usize>,
    /// Rows with fewer observations than this are left out, so no figure stands for one user
    #[arg(long)]
    min_count: Option<usize>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let manager = db::manager();
    if let Some(name) = connection.as_deref().filter(|name| !name.is_empty()) {
        if !manager.connection_names().iter().any(|known| known == name) {
            console.error(format!("Database connection [{name}] not configured."));

            return Ok(1);
        }
        manager.set_default_connection(name);
    }
    let _in_memory = run::read_only();

    let options = Options {
        cutoffs: cutoffs.unwrap_or(6),
        min_categorised: min_categorised.unwrap_or(90.0),
        min_users: min_users.unwrap_or(20),
    };
    let run = Run::start(&options).await?;
    php_output::info(console, &run.outcome.eligible);
    php_output::info(console, &run.outcome.cutoffs);
    if run.outcome.too_few {
        php_output::warn(
            console,
            "Too few eligible users to report figures that stand for no one.",
        );

        return Ok(0);
    }

    let mut progress = console.progress(run.users.len() as u64, "")?;
    let outcome = run
        .observe_each(
            |user, space_id, cutoffs, actuals_end| async move {
                Box::pin(observer::observe(&user, space_id, &cutoffs, actuals_end)).await
            },
            || progress.advance(1),
        )
        .await;
    // A refused write stops the run: the bar is closed first, as PHP's is left at its last step.
    progress.finish("")?;
    let outcome = outcome?;
    console.new_line();

    php_output::info(
        console,
        &format!(
            "Spaces measured: {} of {}",
            outcome.spaces - outcome.failures.values().sum::<usize>(),
            outcome.spaces
        ),
    );
    print_report(&outcome.report, min_count.unwrap_or(10).max(1), console);
    for (class, count) in &outcome.failures {
        php_output::warn(
            console,
            &format!("{count} space(s) failed with {class}: the figures above leave them out"),
        );
    }

    Ok(u8::from(!outcome.failures.is_empty()))
}

fn print_report(report: &Report, min_count: usize, console: &mut Console) {
    console.new_line();
    php_output::info(
        console,
        "Baselines: a flat balance and the 3-month average net flow (the v1 forecast cannot be rebuilt as of a cut-off).",
    );
    php_output::info(
        console,
        "The all-accounts total adds the accounts in the user's own currency only; its band is the sum of theirs.",
    );
    php_output::table(
        console,
        [
            "Closing balance",
            "Months",
            "N",
            "Median |error|",
            "p10 actual/forecast",
            "p90 actual/forecast",
            "Actual above",
            "Inside band",
        ],
        &report
            .rows(&series::BALANCES, min_count)
            .into_iter()
            .map(|row| {
                [
                    row.series.to_owned(),
                    row.horizon.to_string(),
                    row.count.to_string(),
                    percent(row.median_error),
                    ratio(row.p10),
                    ratio(row.p90),
                    percent(Some(row.above)),
                    percent(row.inside_band),
                ]
            })
            .collect::<Vec<_>>(),
    );
    php_output::table(
        console,
        [
            "Income and spend",
            "Month",
            "N",
            "Median |error|",
            "WAPE",
            "p10 actual/forecast",
            "p90 actual/forecast",
            "Actual above",
            "Inside band",
            "Band for 80 %",
        ],
        &report
            .rows(&series::FLOWS, min_count)
            .into_iter()
            .map(|row| {
                [
                    row.series.to_owned(),
                    row.horizon.to_string(),
                    row.count.to_string(),
                    percent(row.median_error),
                    percent(row.weighted_error),
                    ratio(row.p10),
                    ratio(row.p90),
                    percent(Some(row.above)),
                    percent(row.inside_band),
                    row.band_for_80
                        .map_or_else(|| "–".to_owned(), |band| format!("±{}", percent(Some(band)))),
                ]
            })
            .collect::<Vec<_>>(),
    );
}
