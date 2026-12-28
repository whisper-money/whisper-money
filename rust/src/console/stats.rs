//! The `stats:*` reports posted to the admin Discord channel, and the `RendersReportToConsole` concern
//! their `--no-discord` flag prints with.

use laravel::console::{Console, command, escape_markup};
use laravel::time::civil::Date;
use laravel::time::tz::TimeZone;
use serde_json::{Value, json};

use crate::config::services::Services;
use crate::config::subscriptions::Subscriptions;
use crate::console::{MADRID, console_output};
use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::services::ai::cohort_report::{self, Report, Week};
use crate::services::ai::report_summarizer;
use crate::services::discord;
use crate::services::stuck_cohort_report;
use crate::services::subscription_stats::{self, Stats};
use crate::support::dates;
use crate::support::money::{self, number_format};

/// Discord's blurple.
const EMBED_COLOR: i64 = 0x0058_65F2;

/// Post yesterday's user and Stripe subscription stats to the Discord admin channel
// @parity command:stats:daily-report
#[command("stats:daily-report")]
pub async fn send_daily_stats_report(
    /// Print the report to the console only, without posting to Discord
    #[arg(long = "no-discord")]
    no_discord: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !Subscriptions::current().await?.enabled {
        console_output::info(console, "Subscriptions are disabled; skipping the daily stats report.");
        return Ok(0);
    }

    let stats = match subscription_stats::collect().await {
        Ok(stats) => stats,
        Err(error) => {
            console_output::error(console, &format!("Stripe API error: {error}"));
            return Ok(1);
        }
    };

    let today = laravel::now()
        .timestamp()
        .to_zoned_datetime(TimeZone::get(MADRID)?)
        .start_of_day()?;
    let yesterday = today.yesterday()?.start_of_day()?;
    let new_users = User::query()
        .filter(User::not_deleted() & User::created_at.between(yesterday.timestamp(), today.timestamp()))
        .count()
        .await?;
    let total_users = User::query()
        .filter(User::not_deleted() & User::created_at.lt(today.timestamp()))
        .count()
        .await?;
    let embed = daily_embed(&stats, new_users, total_users, yesterday.date());

    if no_discord {
        print_embeds(console, &[embed]);
        console_output::info(console, "Skipped Discord (--no-discord).");
        return Ok(0);
    }

    let webhook_url = Services::current().await?.discord_webhook_url;
    discord::send(webhook_url.as_deref(), "", vec![embed]).await?;
    console_output::info(console, "Daily stats report sent to Discord.");

    Ok(0)
}

/// `SendDailyStatsReportCommand::buildEmbed()`.
fn daily_embed(stats: &Stats, new_users: u64, total_users: u64, day: Date) -> Value {
    let mut fields = vec![json!({
        "name": "👥 Usuarios",
        "value": format!("Nuevos ayer: **{new_users}**\nTotal: **{total_users}**"),
        "inline": false,
    })];
    let currencies = stats.by_currency();
    for (currency, (active, trialing)) in &currencies {
        let money = |amount: f64| money::format(money::to_minor(amount, currency), currency);
        let projected = active.mrr + trialing.mrr;
        let lines = [
            format!("Activas: **{}** ({} de MRR)", active.count, money(active.mrr)),
            format!("En prueba: **{}** ({} de MRR)", trialing.count, money(trialing.mrr)),
            format!(
                "MRR/ARR actual: **{}** / **{}**",
                money(active.mrr),
                money(active.mrr * 12.0)
            ),
            format!(
                "MRR/ARR previsto: **{}** / **{}**",
                money(projected),
                money(projected * 12.0)
            ),
        ];
        fields.push(json!({
            "name": format!("💳 {}", currency.to_uppercase()),
            "value": lines.join("\n"),
            "inline": false,
        }));
    }
    if currencies.is_empty() {
        fields.push(json!({
            "name": "💳 Suscripciones",
            "value": "No hay suscripciones activas ni en prueba.",
            "inline": false,
        }));
    }

    json!({
        "title": format!("📊 Estadísticas diarias — {}", spanish_day(day)),
        "color": EMBED_COLOR,
        "fields": fields,
    })
}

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
        console_output::info(console, "Subscriptions are disabled; skipping the AI cohort report.");
        return Ok(0);
    }

    let report = cohort_report::collect(weeks).await?;
    let summary = report_summarizer::summarize(
        "ai-cohort-report",
        cohort_report::SUMMARY_CONTEXT,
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

    discord::send(report_webhook_url().await?.as_deref(), "", vec![embed]).await?;
    console.info("AI cohort report sent to Discord.");

    Ok(0)
}

/// Post the weekly paywall stuck-cohort report (banked users without a valid subscription) to Discord
// @parity command:stats:stuck-cohort-report
#[command("stats:stuck-cohort-report")]
pub async fn send_stuck_cohort_report(
    /// Print the report to the console only, without posting to Discord
    #[arg(long = "no-discord")]
    no_discord: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let report = stuck_cohort_report::collect().await?;
    let embed = stuck_cohort_embed(&report);

    if no_discord {
        print_embeds(console, &[embed]);
        console_output::info(console, "Skipped Discord (--no-discord).");
        return Ok(0);
    }

    discord::send(report_webhook_url().await?.as_deref(), "", vec![embed]).await?;
    console_output::info(console, "Stuck cohort report sent to Discord.");

    Ok(0)
}

/// The webhook the weekly reports post to: their own channel, or the admin one.
pub(super) async fn report_webhook_url() -> laravel::Result<Option<String>> {
    let services = Services::current().await?;

    Ok(services
        .discord_ai_cohort_webhook_url
        .filter(|url| !url.is_empty())
        .or(services.discord_webhook_url))
}

/// `SendStuckCohortReportCommand::buildEmbed()`.
fn stuck_cohort_embed(report: &stuck_cohort_report::Report) -> Value {
    let snapshot = &report.snapshot;
    let mut lines = vec![
        format!("Stuck       {}", snapshot.stuck_count),
        format!("Onboarded   {}", snapshot.onboarded_count),
        format!("Stuck rate  {}%", short_pct(report.stuck_pct())),
        String::new(),
    ];
    match (&report.previous, report.pct_delta, report.stuck_delta) {
        (Some(previous), Some(pct_delta), Some(stuck_delta)) => lines.push(format!(
            "vs {}: {}{} pp · {}{stuck_delta} stuck",
            previous.date.strftime("%d %b"),
            if pct_delta > 0.0 { "+" } else { "" },
            short_pct(pct_delta),
            if stuck_delta > 0 { "+" } else { "" },
        )),
        _ => lines.push("First snapshot — no previous week to compare.".to_owned()),
    }

    json!({
        "title": "🪤 Paywall — Weekly Stuck Cohort",
        "description": format!("```\n{}\n```", lines.join("\n")),
        "color": 0x00ED_4245,
        "fields": [
            {
                "name": "Definition",
                "value": "Stuck = onboarded users with a non-deleted banking connection but no valid subscription (active/trialing/past_due, or canceled but still within the grace period).",
                "inline": false,
            },
            {
                "name": "Denominator",
                "value": "Stuck rate = stuck / onboarded users (`onboarded_at` not null) — the population that has reached the paywall.",
                "inline": false,
            },
        ],
    })
}

/// `formatPct()`: two places, trailing zeros and point dropped.
fn short_pct(value: f64) -> String {
    // `number_format($value, 2, '.', '')`: no thousands separator.
    let text = number_format(value, 2).replace(',', "");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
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
                "retained_rate": rate_json(row.retained_rate, row.retained, row.eligible),
                "trial_rate": rate_json(row.trial_rate, row.trial, row.eligible),
                "paid_rate": rate_json(row.paid_rate, row.paid, row.eligible),
                "ai_accepted_rate": rate_json(row.ai_accepted_rate, row.ai_accepted, row.eligible),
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
pub(super) fn rate_json(rate: Option<f64>, count: i64, eligible: i64) -> Value {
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
    if row.eligible == 0 {
        return "—".to_owned();
    }

    match rate {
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
pub(super) fn percent(rate: f64) -> String {
    #[allow(clippy::cast_possible_truncation, reason = "a share between 0 and 100")]
    let percent = (rate * 100.0).round() as i64;
    format!("{percent}%")
}

/// Carbon's `translatedFormat('D, d M Y')` in Spanish: `mié., 17 jun. 2026`.
fn spanish_day(day: Date) -> String {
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
pub(super) fn pad_left(text: &str, width: usize) -> String {
    format!("{}{text}", " ".repeat(width.saturating_sub(text.len())))
}

/// `sprintf('%-9s')`, in bytes as [`pad_left`].
pub(super) fn pad_right(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.len())))
}

/// `RendersReportToConsole::printEmbeds()`: the embeds as plain console output, titles in bold.
fn print_embeds(console: &mut Console, embeds: &[Value]) {
    let text = |value: &Value| plain_text(value.as_str().unwrap_or_default());
    for embed in embeds {
        if embed["title"].as_str().is_some_and(|title| !title.is_empty()) {
            console.new_line();
            console.markup(format!("<options=bold>{}</>", escape_markup(text(&embed["title"]))));
        }
        if embed["description"]
            .as_str()
            .is_some_and(|description| !description.is_empty())
        {
            console.line(text(&embed["description"]));
        }
        for field in embed["fields"].as_array().into_iter().flatten() {
            console.new_line();
            console.markup(format!("<options=bold>{}</>", escape_markup(text(&field["name"]))));
            console.line(text(&field["value"]));
        }
    }
}

/// Discord markdown (code fences, bold) stripped, for readable console output.
fn plain_text(text: &str) -> String {
    crate::support::strings::trim(&text.replace("```", "").replace("**", "")).to_owned()
}
