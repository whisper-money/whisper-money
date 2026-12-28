//! `stats:subscription-funnel`: the weekly registration -> subscription -> paid funnel posted to the
//! admin Discord channel.

use laravel::console::{Console, command};
use serde_json::{Value, json};

use super::console_output;
use super::stats::{pad_left, pad_right, percent, rate_json, report_webhook_url};
use crate::config::subscriptions::Subscriptions;
use crate::services::ai::report_summarizer;
use crate::services::discord;
use crate::services::subscription_funnel::{self, Report, Week};

/// Discord's green.
const EMBED_COLOR: i64 = 0x0057_F287;

/// Post the weekly registration -> subscription -> paid funnel to Discord
// @parity command:stats:subscription-funnel
#[command("stats:subscription-funnel")]
pub async fn send_subscription_funnel_report(
    /// Number of weekly cohorts to include
    #[arg(long)]
    weeks: Option<i64>,
    /// Print the report to the console only, without posting to Discord
    #[arg(long = "no-discord")]
    no_discord: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    if !Subscriptions::current().await?.enabled {
        console_output::info(
            console,
            "Subscriptions are disabled; skipping the subscription funnel report.",
        );
        return Ok(());
    }

    let report = subscription_funnel::collect(weeks).await?;
    let summary = report_summarizer::summarize(
        "subscription-funnel",
        subscription_funnel::SUMMARY_CONTEXT,
        &summary_payload(&report),
        !no_discord,
    )
    .await;

    if let Some(summary) = &summary {
        console.line(summary);
        console.new_line();
    }
    for line in table_lines(&report) {
        console.line(line);
    }

    if no_discord {
        console_output::info(console, "Skipped Discord (--no-discord).");
        return Ok(());
    }

    let embed = embed(&report, summary.as_deref());
    discord::send(report_webhook_url().await?.as_deref(), "", vec![embed]).await?;
    console_output::info(console, "Subscription funnel report sent to Discord.");

    Ok(())
}

/// `tableLines()`: one row per week, in Spanish.
fn table_lines(report: &Report) -> Vec<String> {
    let row = |cells: [&str; 7]| {
        let [week, counts @ ..] = cells;
        counts
            .iter()
            .fold(pad_right(week, 9), |line, cell| format!("{line} {}", pad_left(cell, 5)))
    };

    let mut lines = vec![row(["Semana", "Reg", "Sub", "Sub%", "Pago", "Pag%", "P/S"])];
    lines.extend(report.weeks.iter().map(|week| {
        let line = row([
            &week.week,
            &week.registered.to_string(),
            &week.subscribed.to_string(),
            &rate_cell(week.subscribed_rate, week.registered),
            &week.paid.to_string(),
            &rate_cell(week.paid_rate, week.registered),
            &rate_cell(week.trial_to_paid_rate, week.subscribed),
        ]);

        if week.surge { line + " ⚡" } else { line }
    }));

    lines
}

/// `rateCell()`: a dash with nobody to divide by, `pdte` until the week is old enough to be scored.
fn rate_cell(rate: Option<f64>, of: i64) -> String {
    match rate {
        _ if of == 0 => "—".to_owned(),
        Some(rate) => percent(rate),
        None => "pdte".to_owned(),
    }
}

/// `summaryPayload()`: the figures the AI summary may talk about, the same ones the table shows.
fn summary_payload(report: &Report) -> Value {
    let weeks: Vec<Value> = report
        .weeks
        .iter()
        .map(|week| {
            json!({
                "week": week.week,
                "registered": week.registered,
                "subscribed": week.subscribed,
                "subscribed_rate": rate_json(week.subscribed_rate, week.subscribed, week.registered),
                "paid": week.paid,
                "paid_rate": rate_json(week.paid_rate, week.paid, week.registered),
                "trial_to_paid_rate": rate_json(week.trial_to_paid_rate, week.paid, week.subscribed),
                "subscribed_mature": week.subscribed_mature,
                "paid_mature": week.paid_mature,
                "signup_surge": week.surge,
            })
        })
        .collect();

    json!({ "longest_trial_days": report.longest_trial_days, "weeks": weeks })
}

/// The mature weeks added up, for reference.
fn totals(report: &Report) -> String {
    let sum = |count: fn(&Week) -> i64| -> i64 { report.weeks.iter().filter(|week| week.paid_mature).map(count).sum() };
    let (registered, subscribed, paid) = (
        sum(|week| week.registered),
        sum(|week| week.subscribed),
        sum(|week| week.paid),
    );
    if registered == 0 {
        return "Aún no hay cohortes maduras.".to_owned();
    }

    #[allow(clippy::cast_precision_loss, reason = "head counts")]
    let share = |count: i64, of: i64| percent(count as f64 / of as f64);
    let of_subscribed = if subscribed > 0 {
        share(paid, subscribed)
    } else {
        "—%".to_owned()
    };

    format!(
        "Registrados  {registered}\nSuscritos    {subscribed} ({})\nPagando      {paid} ({} de registros · {of_subscribed} de suscritos)",
        share(subscribed, registered),
        share(paid, registered),
    )
}

/// `buildEmbed()`: the table, opened by the summary when there is one.
fn embed(report: &Report, summary: Option<&str>) -> Value {
    let table = format!("```\n{}\n```", table_lines(report).join("\n"));
    let description = match summary {
        Some(summary) => format!("{summary}\n\n{table}"),
        None => table,
    };

    json!({
        "title": "💸 Embudo de suscripción — cohortes semanales",
        "description": description,
        "color": EMBED_COLOR,
        "fields": [
            {
                "name": "Cohortes maduras (referencia)",
                "value": format!("```\n{}\n```", totals(report)),
                "inline": false,
            },
            {
                "name": "Leyenda",
                "value": "Reg = registros · Sub = empezó un plan ≤30d después de registrarse · Pago = ese plan se cobró al pasar su prueba (activo, o cancelado solo después de cobrarse) · Sub%/Pag% sobre registros · P/S = pago ÷ suscritos · `pdte` = cohorte demasiado joven para puntuarla · ⚡ = pico de registros",
                "inline": false,
            },
            {
                "name": "⚠️ Solo orientativo",
                "value": "Las cohortes se comparan a la misma edad. Las semanas con pico (⚡, p. ej. lanzamiento o marketing) llegan por otro canal de adquisición y no están controladas — compara semanas orgánicas entre sí. No es un test aleatorizado: las semanas del experimento A/B de prueba (control/reduced/pay_now) siguen dentro de la ventana y no son comparables con las posteriores.",
                "inline": false,
            },
        ],
    })
}
