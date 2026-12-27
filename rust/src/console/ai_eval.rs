//! `EvaluateCategorizationCommand`: the categorization backends scored against the categories users
//! picked by hand, as [`evaluation`] runs them, rendered for the console and a CSV.

use std::collections::HashMap;

use indexmap::IndexMap;
use laravel::console::{Console, command};
use laravel::storage;
use laravel::str::Uuid;

use super::ai::{user_by_email_or_id, yes_no};
use crate::config::ai::{AiCategorization, TypeSafe};
use crate::services::ai::evaluation::{self, BackendRun, Candidate, Group};
use crate::support::money;

/// What the CSV holds for each backend: a run that failed fills the first with `FAILED`.
const CSV_COLUMNS_PER_BACKEND: [&str; 4] = ["category", "confidence", "unambiguous", "correct"];

/// Confidence ranges for the calibration table, as `[from, to)`.
const CALIBRATION_BUCKETS: [(f64, f64); 5] = [(0.0, 0.5), (0.5, 0.7), (0.7, 0.85), (0.85, 0.95), (0.95, 1.01)];

/// Evaluate the AI categorization backends against hand-categorized transactions
///
/// Compares them on the same sample: accuracy, calibration, latency and cost. Meant for a local
/// copy of prod; nothing is written to the database.
// @parity command:ai:categorization-eval
#[command("ai:categorization-eval")]
pub async fn categorization_eval(
    /// Backends to evaluate: gemini, jev (default: both)
    #[arg(long)]
    backend: Vec<String>,
    /// Transactions to evaluate
    #[arg(long, default_value_t = 300)]
    sample: i64,
    /// Most transactions taken from a single user
    #[arg(long = "per-user", default_value_t = 20)]
    per_user: i64,
    /// Seed for a reproducible sample
    #[arg(long)]
    seed: Option<i64>,
    /// Only sample this user (id or email)
    #[arg(long)]
    user: Option<String>,
    /// Gemini model to use instead of ai_categorization.model
    #[arg(long = "gemini-model")]
    gemini_model: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let gemini_model = gemini_model
        .filter(|model| !model.is_empty())
        .unwrap_or_else(|| laravel::config().section::<AiCategorization>().model.clone());
    let Some(candidates) = eval_candidates(&backend, &gemini_model, console).await? else {
        return Ok(1);
    };
    let Some(groups) = eval_sample(sample, per_user, seed, user.as_deref(), console).await? else {
        return Ok(1);
    };

    // Keyed by backend as PHP's `$runs[$name]`: a backend named twice runs twice, and its last run
    // takes the first one's place.
    let mut runs: IndexMap<&str, BackendRun> = IndexMap::new();
    for candidate in &candidates {
        console.info(format!("Running {}…", candidate.name()));
        let total = groups.iter().map(|group| group.transactions.len()).sum::<usize>();
        let started = std::time::Instant::now();
        let run = {
            let mut progress = console.progress(total as u64, candidate.name())?;
            let run = evaluation::run(candidate, &groups, |count| progress.advance(count as u64)).await;
            progress.finish("")?;
            run
        };
        console.line(format!("Wall time: {:.1}s", started.elapsed().as_secs_f64()));
        runs.insert(candidate.name(), run);
    }
    let runs: Vec<BackendRun> = runs.into_values().collect();

    let expected: HashMap<Uuid, Uuid> = groups
        .iter()
        .flat_map(|group| &group.transactions)
        .filter_map(|transaction| Some((transaction.id, transaction.category_id?)))
        .collect();
    render_eval_summary(&runs, &expected, console).await?;
    render_calibration(&runs, &expected, console);
    render_head_to_head(&runs, &expected, console);
    for run in &runs {
        for (error, times) in run.error_counts() {
            console.warn(format!("{}: {times}× {error}", run.backend));
        }
    }
    let path = write_eval_csv(&runs, &groups).await?;
    console.info(format!("Per-transaction results: {path}"));

    Ok(0)
}

/// `backends()`: the backends `--backend` names (both when none), or `None` after saying why not.
async fn eval_candidates(
    names: &[String],
    gemini_model: &str,
    console: &mut Console,
) -> laravel::Result<Option<Vec<Candidate>>> {
    let names: Vec<&str> = if names.is_empty() {
        Candidate::NAMES.to_vec()
    } else {
        names.iter().map(String::as_str).collect()
    };
    let (candidates, unknown): (Vec<_>, Vec<_>) = names
        .iter()
        .map(|name| Candidate::parse(name, gemini_model).ok_or(*name))
        .partition(Result::is_ok);
    if !unknown.is_empty() {
        let unknown: Vec<&str> = unknown.into_iter().filter_map(Result::err).collect();
        console.error(format!("Unknown backend: {}. Use gemini or jev.", unknown.join(", ")));
        return Ok(None);
    }
    let candidates: Vec<Candidate> = candidates.into_iter().filter_map(Result::ok).collect();
    if candidates.contains(&Candidate::Jev) && !TypeSafe::enabled().await? {
        console.error("Jev needs TYPESAFE_API_KEY.");
        return Ok(None);
    }

    Ok(Some(candidates))
}

/// `sample()`: the sample to send, or `None` when there is none or the person running it declines.
async fn eval_sample(
    size: i64,
    per_user: i64,
    seed: Option<i64>,
    user: Option<&str>,
    console: &mut Console,
) -> laravel::Result<Option<Vec<Group>>> {
    let user_id = match user.filter(|user| !user.is_empty()) {
        Some(identifier) => match user_by_email_or_id(identifier).await? {
            Some(user) => Some(user.id),
            None => {
                console.error("User not found.");
                return Ok(None);
            }
        },
        None => None,
    };
    let seed = seed.unwrap_or_else(random_seed);
    let groups = evaluation::sample(
        usize::try_from(size).unwrap_or(0),
        usize::try_from(per_user.max(1)).unwrap_or(1),
        seed,
        user_id,
    )
    .await?;
    let total: usize = groups.iter().map(|group| group.transactions.len()).sum();
    if total == 0 {
        console.warn("No hand-categorized transactions from users with an active AI consent.");
        return Ok(None);
    }
    console.line(format!(
        "Sample: {total} transactions from {} users (seed {seed})",
        groups.len()
    ));

    Ok(console
        .confirm("Send them to the selected providers?")
        .default(true)
        .await?
        .then_some(groups))
}

/// `renderSummary()`: one column per backend.
async fn render_eval_summary(
    runs: &[BackendRun],
    expected: &HashMap<Uuid, Uuid>,
    console: &mut Console,
) -> laravel::Result<()> {
    let config = laravel::config().section::<AiCategorization>().clone();
    let (label_bar, rule_bar) = (config.label_confidence, config.rule_confidence);
    let mut columns: Vec<Vec<String>> = Vec::new();
    for run in runs {
        let answered = run.sent() - run.failed.len();
        let all = run.tally(expected, |_| true);
        let applied = run.tally(expected, |prediction| prediction.confidence >= label_bar);
        let rules = run.tally(expected, |prediction| {
            prediction.merchant_unambiguous && prediction.confidence >= rule_bar
        });
        let cost = run.cost().await?;
        #[allow(clippy::cast_precision_loss, reason = "a transaction count")]
        let per_thousand = match cost {
            Some(cost) if run.sent() > 0 => format!("${:.4}", cost / run.sent() as f64 * 1000.0),
            _ => "—".to_owned(),
        };
        columns.push(vec![
            run.model.clone(),
            format!("{} / {}", run.sent(), run.failed.len()),
            share(all.correct, answered),
            share(all.count, answered),
            share(all.correct, all.count),
            share(applied.count, answered),
            share(applied.correct, applied.count),
            share(rules.count, answered),
            share(rules.correct, rules.count),
            format!("{:.2}s / {:.2}s", run.latency(0.5), run.latency(0.95)),
            run.retries.to_string(),
            format!("{} / {}", tokens(run.tokens.input), tokens(run.tokens.output)),
            cost.map_or_else(
                || "unknown (no price for model)".to_owned(),
                |cost| format!("${cost:.4}"),
            ),
            per_thousand,
        ]);
    }
    let metrics = [
        "Model".to_owned(),
        "Sent / failed".to_owned(),
        "Accuracy (all answered calls)".to_owned(),
        "Coverage (gave a category)".to_owned(),
        "Precision when it gives one".to_owned(),
        format!("Auto-applied (≥ {})", money::php_float_string(label_bar)),
        "Precision of auto-applied".to_owned(),
        format!("Rule candidates (≥ {}, unambiguous)", money::php_float_string(rule_bar)),
        "Precision of rule candidates".to_owned(),
        "Latency per call p50 / p95".to_owned(),
        "Retries".to_owned(),
        "Tokens in / out".to_owned(),
        "Cost of this run".to_owned(),
        "Cost per 1,000 transactions".to_owned(),
    ];

    let mut headers = vec![String::new()];
    headers.extend(runs.iter().map(|run| run.backend.to_owned()));
    let rows = metrics
        .iter()
        .enumerate()
        .map(|(index, metric)| {
            let mut row = vec![metric.clone()];
            row.extend(columns.iter().map(|column| column[index].clone()));
            row
        })
        .collect();
    one_column_per_backend(console, headers, rows);

    Ok(())
}

/// `renderCalibration()`: precision per confidence range. A well-calibrated model is right about
/// 90 % of the time when it says 0.9, which is what makes the label bar meaningful.
fn render_calibration(runs: &[BackendRun], expected: &HashMap<Uuid, Uuid>, console: &mut Console) {
    let mut headers = vec!["Confidence".to_owned()];
    headers.extend(runs.iter().map(|run| format!("{} (n · precision)", run.backend)));
    let rows = CALIBRATION_BUCKETS
        .iter()
        .map(|&(from, to)| {
            let mut row = vec![format!("{from:.2} – {:.2}", to.min(1.0))];
            row.extend(runs.iter().map(|run| {
                let bucket = run.tally(expected, |prediction| {
                    prediction.confidence >= from && prediction.confidence < to
                });
                format!("{} · {}", bucket.count, share(bucket.correct, bucket.count))
            }));
            row
        })
        .collect();
    one_column_per_backend(console, headers, rows);
}

/// A table with a label column and one column per backend evaluated (one or two).
fn one_column_per_backend(console: &mut Console, headers: Vec<String>, rows: Vec<Vec<String>>) {
    fn fixed<const N: usize>(cells: Vec<String>) -> [String; N] {
        cells
            .try_into()
            .unwrap_or_else(|cells: Vec<String>| panic!("{} cells for {N} columns", cells.len()))
    }

    match headers.len() {
        2 => console.table(fixed::<2>(headers), rows.into_iter().map(fixed::<2>)),
        _ => console.table(fixed::<3>(headers), rows.into_iter().map(fixed::<3>)),
    }
}

/// `renderHeadToHead()`: with two backends, which got each transaction right.
fn render_head_to_head(runs: &[BackendRun], expected: &HashMap<Uuid, Uuid>, console: &mut Console) {
    let [first, second] = runs else {
        return;
    };
    let mut outcomes = [0_usize; 4];
    for (id, category_id) in expected {
        let (Some(first_answer), Some(second_answer)) = (first.predictions.get(id), second.predictions.get(id)) else {
            continue;
        };
        let first_right = first_answer.category_id == Some(*category_id);
        let second_right = second_answer.category_id == Some(*category_id);
        outcomes[match (first_right, second_right) {
            (true, true) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (false, false) => 3,
        }] += 1;
    }
    let labels = [
        "Both right".to_owned(),
        format!("Only {} right", first.backend),
        format!("Only {} right", second.backend),
        "Both wrong or empty".to_owned(),
    ];
    console.table(
        ["Head to head", "Transactions"],
        labels
            .into_iter()
            .zip(outcomes)
            .map(|(label, count)| [label, count.to_string()]),
    );
}

/// `writeCsv()`: one row per transaction with every backend's answer side by side, for reading the
/// misses. It holds user data, so it stays on the local disk.
async fn write_eval_csv(runs: &[BackendRun], groups: &[Group]) -> laravel::Result<String> {
    let mut header: Vec<String> = [
        "user_id",
        "transaction_id",
        "description",
        "amount",
        "currency",
        "expected",
    ]
    .map(str::to_owned)
    .to_vec();
    for run in runs {
        for column in CSV_COLUMNS_PER_BACKEND {
            header.push(format!("{}_{column}", run.backend));
        }
    }
    let mut csv = php_csv_line(&header);
    for group in groups {
        for transaction in &group.transactions {
            let expected = transaction.category_id;
            let path_of = |category_id: Option<Uuid>| {
                category_id
                    .and_then(|id| group.catalog.path_for_category_id(id))
                    .unwrap_or_default()
                    .to_owned()
            };
            let mut row = vec![
                group.user_id.to_string(),
                transaction.id.to_string(),
                transaction.description.clone(),
                transaction.amount.to_string(),
                transaction.currency_code.clone(),
                path_of(expected),
            ];
            for run in runs {
                match run.predictions.get(&transaction.id) {
                    None => row.extend(["FAILED", "", "", ""].map(str::to_owned)),
                    Some(prediction) => row.extend([
                        path_of(prediction.category_id),
                        format!("{:.3}", prediction.confidence),
                        yes_no(prediction.merchant_unambiguous).to_owned(),
                        yes_no(prediction.category_id == expected).to_owned(),
                    ]),
                }
            }
            csv.push_str(&php_csv_line(&row));
        }
    }

    let file = format!("ai-eval/{}.csv", laravel::now().strftime("%Y%m%d-%H%M%S"));
    let disk = storage::disk("local")?;
    disk.put(&file, csv).await?;

    Ok(disk.path(&file)?.map_or(file, |path| path.display().to_string()))
}

/// A row as PHP's `fputcsv()` writes it: a field holding a delimiter, quote, space, tab, line break
/// or backslash is quoted, its quotes doubled.
fn php_csv_line(fields: &[String]) -> String {
    let quoted: Vec<String> = fields
        .iter()
        .map(|field| {
            if field.contains([',', '"', ' ', '\t', '\r', '\n', '\\']) {
                format!("\"{}\"", field.replace('"', "\"\""))
            } else {
                field.clone()
            }
        })
        .collect();

    format!("{}\n", quoted.join(","))
}

/// `random_int(1, PHP_INT_MAX)`.
fn random_seed() -> i64 {
    let bytes = laravel::str::uuid().into_bytes();
    let mut first = [0; 8];
    first.copy_from_slice(&bytes[..8]);

    (i64::from_le_bytes(first) & i64::MAX).max(1)
}

/// `rate()`: `12.5% (1/8)`, or `—` out of nothing.
fn share(part: usize, whole: usize) -> String {
    if whole == 0 {
        return "—".to_owned();
    }
    #[allow(clippy::cast_precision_loss, reason = "transaction counts")]
    let percent = part as f64 / whole as f64 * 100.0;

    format!("{percent:.1}% ({part}/{whole})")
}

/// `number_format()` of a token count: `1,000,000`.
fn tokens(count: i64) -> String {
    #[allow(clippy::cast_precision_loss, reason = "a token count, far below 2^53")]
    let count = count as f64;

    money::number_format(count, 0)
}
