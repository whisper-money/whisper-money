//! The `stats:*` reports posted to the admin Discord channel: `SendAiCohortReportCommand`, and the
//! `RendersReportToConsole` concern their `--no-discord` flag prints with.

use laravel::console::{Console, command, escape_markup};
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

use crate::config::services::Services;
use crate::config::subscriptions::Subscriptions;
use crate::services::ai::cohort_report::{self, Report, Week};
use crate::services::ai::report_summarizer;
use crate::services::discord;
use crate::support::dates;

/// What the AI summary is looking at, and which periods it must compare.
const AI_COHORT_SUMMARY_CONTEXT: &str = include_str!("../services/ai/prompts/ai_cohort_report_context.txt");

/// Discord's blurple.
const EMBED_COLOR: i64 = 0x0058_65F2;

/// Post the weekly AI-suggestions cohort retention/conversion report to Discord
// @parity command:stats:ai-cohort-report
#[command("stats:ai-cohort-report")]
pub async fn ai_cohort_report(
    /// Number of weekly cohorts to include
    #[arg(long)]
    weeks: Option<i64>,
    /// Print the report to the console only, without posting to Discord
    #[arg(long = "no-discord")]
    no_discord: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !Subscriptions::current().await?.enabled {
        console.info("Subscriptions are disabled; skipping the AI cohort report.");
        return Ok(0);
    }

    let report = cohort_report::collect(weeks).await?;
    let summary = report_summarizer::summarize(
        "ai-cohort-report",
        AI_COHORT_SUMMARY_CONTEXT,
        &summary_payload(&report),
        !no_discord,
    )
    .await;
    let embed = cohort_embed(&report, summary.as_deref());

    if no_discord {
        print_embeds(console, &[embed]);
        console.info("Skipped Discord (--no-discord).");
        return Ok(0);
    }

    let services = Services::current().await?;
    let webhook_url = services
        .discord_ai_cohort_webhook_url
        .filter(|url| !url.is_empty())
        .or(services.discord_webhook_url);
    discord::send(webhook_url.as_deref(), "", vec![embed]).await?;
    console.info("AI cohort report sent to Discord.");

    Ok(0)
}

/// `summaryPayload()`: the figures the AI summary may talk about, the same ones the table shows.
fn summary_payload(report: &Report) -> Value {
    let weeks: Vec<Value> = report
        .weeks
        .iter()
        .map(|row| {
            json!({
                "week": row.week,
                "eligible": row.eligible,
                "retained_rate": php_ratio(row.retained_rate, row.retained, row.eligible),
                "trial_rate": php_ratio(row.trial_rate, row.trial, row.eligible),
                "paid_rate": php_ratio(row.paid_rate, row.paid, row.eligible),
                "ai_accepted_rate": php_ratio(row.ai_accepted_rate, row.ai_accepted, row.eligible),
                "phase": row.phase,
                "retention_mature": row.retention_mature,
                "paid_mature": row.paid_mature,
                "signup_surge": row.surge,
            })
        })
        .collect();

    json!({ "release_week": report.release_week, "weeks": weeks })
}

/// A rate as PHP's `$count / $eligible` gives it: an integer when the division is exact (`1`, not
/// `1.0`), which is how the model sees it.
fn php_ratio(rate: Option<f64>, count: i64, eligible: i64) -> Value {
    match rate {
        Some(_) if eligible != 0 && count % eligible == 0 => json!(count / eligible),
        Some(rate) => json!(rate),
        None => Value::Null,
    }
}

/// `buildEmbed()`: the Spanish table of cohorts, opened by the summary when there is one.
fn cohort_embed(report: &Report, summary: Option<&str>) -> Value {
    let mut lines = vec![format!(
        "{} {} {} {} {} {}",
        pad_right("Semana", 9),
        pad_left("Eleg", 5),
        pad_left("Ret", 6),
        pad_left("Prueba", 6),
        pad_left("Pago", 6),
        pad_left("IA", 5)
    )];
    for row in &report.weeks {
        let mut flags = String::new();
        if report.release_week.as_deref() == Some(row.week.as_str()) {
            flags.push_str(" 🚀");
        }
        if row.surge {
            flags.push_str(" ⚡");
        }
        lines.push(format!(
            "{} {} {} {} {} {}{flags}",
            pad_right(&row.week, 9),
            pad_left(&row.eligible.to_string(), 5),
            pad_left(&rate_cell(row.retained_rate, row.retention_mature, row), 6),
            pad_left(&rate_cell(row.trial_rate, row.retention_mature, row), 6),
            pad_left(&rate_cell(row.paid_rate, row.paid_mature, row), 6),
            pad_left(&ai_cell(row), 5),
        ));
    }

    let release = match (report.release_at, &report.release_week) {
        (Some(release_at), Some(week)) => format!(
            "Primer consentimiento de IA (ancla de lanzamiento): {} · semana {week} 🚀",
            spanish_day(release_at.to_zoned_datetime(TimeZone::UTC).date())
        ),
        _ => "Todavía no hay ningún consentimiento de IA — la función no está activa en producción.".to_owned(),
    };
    let table = format!("```\n{}\n```", lines.join("\n"));
    let description = match summary {
        Some(summary) => format!("{summary}\n\n{table}"),
        None => table,
    };

    json!({
        "title": "🤖 Sugerencias con IA — informe de cohortes semanales",
        "description": description,
        "color": EMBED_COLOR,
        "fields": [
            {"name": "Ancla de lanzamiento", "value": release, "inline": false},
            {
                "name": "Leyenda",
                "value": "Eleg = usuarios con ≥50 transacciones en sus primeros 7 días · Ret = activos ≥14d después de registrarse · Prueba = se suscribieron ≤14d · Pago = suscripción activa ≤30d · IA = aceptaron el consentimiento de IA · `pdte` = cohorte demasiado joven para puntuarla · ⚡ = pico de registros",
                "inline": false,
            },
            {
                "name": "⚠️ Solo orientativo",
                "value": "Es una comparación antes/después, no un test aleatorizado. Las cohortes se comparan a la misma edad. Las semanas con pico (⚡, p. ej. lanzamiento o YouTube) llegan por otro canal de adquisición y no están controladas — compara semanas orgánicas entre sí. La confianza se construye a lo largo de un trimestre, no en un solo mes.",
                "inline": false,
            },
        ],
    })
}

fn rate_cell(rate: Option<f64>, mature: bool, row: &Week) -> String {
    match rate {
        _ if row.eligible == 0 => "—".to_owned(),
        Some(rate) if mature => percent(rate),
        _ => "pdte".to_owned(),
    }
}

fn ai_cell(row: &Week) -> String {
    match row.ai_accepted_rate {
        Some(rate) if row.eligible != 0 => percent(rate),
        _ => "—".to_owned(),
    }
}

/// `((int) round($rate * 100)).'%'`: PHP rounds half away from zero, as `f64::round` does.
fn percent(rate: f64) -> String {
    #[allow(clippy::cast_possible_truncation, reason = "a share between 0 and 100")]
    let percent = (rate * 100.0).round() as i64;
    format!("{percent}%")
}

/// Carbon's `translatedFormat('D, d M Y')` in Spanish: `mié., 17 jun. 2026`.
fn spanish_day(day: laravel::time::civil::Date) -> String {
    const WEEKDAYS: [&str; 7] = ["dom.", "lun.", "mar.", "mié.", "jue.", "vie.", "sáb."];

    format!(
        "{}, {:02} {} {}",
        WEEKDAYS[usize::try_from(day.weekday().to_sunday_zero_offset()).unwrap_or(0)],
        day.day(),
        dates::short_month_name(day, "es"),
        day.year()
    )
}

/// `sprintf('%5s')`, which pads to a width in bytes, not characters: `—` takes three of them, so
/// the columns line up as PHP's do.
fn pad_left(text: &str, width: usize) -> String {
    format!("{}{text}", " ".repeat(width.saturating_sub(text.len())))
}

/// `sprintf('%-9s')`, in bytes as [`pad_left`].
fn pad_right(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.len())))
}

/// `RendersReportToConsole::printEmbeds()`: the embeds as plain console output.
fn print_embeds(console: &mut Console, embeds: &[Value]) {
    for embed in embeds {
        if let Some(title) = embed["title"].as_str().filter(|title| !title.is_empty()) {
            console.new_line();
            console.line(format!("<options=bold>{}</>", escape_markup(plain_text(title))));
        }
        if let Some(description) = embed["description"].as_str().filter(|text| !text.is_empty()) {
            console.line(escape_markup(plain_text(description)));
        }
        for field in embed["fields"].as_array().into_iter().flatten() {
            console.new_line();
            console.line(format!(
                "<options=bold>{}</>",
                escape_markup(plain_text(field["name"].as_str().unwrap_or_default()))
            ));
            console.line(escape_markup(plain_text(field["value"].as_str().unwrap_or_default())));
        }
    }
}

/// Discord markdown (code fences, bold) stripped, for readable console output.
fn plain_text(text: &str) -> String {
    crate::support::php_str::trim(&text.replace("```", "").replace("**", "")).to_owned()
}
