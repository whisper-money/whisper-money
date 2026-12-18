//! `App\Console\Commands\PreviewMonthlySummaryCommand`.

use laravel::console::{Console, command};
use laravel::mail;
use laravel::model::{Relation, create};
use laravel::time::civil::Date;

use super::{closed_month, deadline};
use crate::config::accounts::Accounts;
use crate::config::monthly_summary::MonthlySummary as Window;
use crate::mail::drip::{MonthlySummaryEmail, MonthlySummaryReminderEmail};
use crate::models::concerns::SoftDeletes;
use crate::models::{MonthlySummary, Transaction, User};
use crate::services::ai::client::AiError;
use crate::services::monthly_summary::{analysis, card, card_picker, summaries};
use crate::support::dates::year_month;
use crate::support::email;

/// The states of the report, in the order they go out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Pro,
    Free,
    ProWithoutAi,
    ShortClosedMonth,
    FirstMonth,
    Reminder,
}

impl Case {
    const ALL: [Self; 6] = [
        Self::Pro,
        Self::Free,
        Self::ProWithoutAi,
        Self::ShortClosedMonth,
        Self::FirstMonth,
        Self::Reminder,
    ];

    /// What `--type` picks it with.
    const fn slug(self) -> &'static str {
        match self {
            Self::Pro => "pro",
            Self::Free => "free",
            Self::ProWithoutAi => "pro-without-ai",
            Self::ShortClosedMonth => "short-closed-month",
            Self::FirstMonth => "first-month",
            Self::Reminder => "reminder",
        }
    }

    /// What the console prints beside it.
    const fn label(self) -> &'static str {
        match self {
            Self::Pro => "1 · Standard, with the analysis",
            Self::Free => "2 · Free, analysis locked",
            Self::ProWithoutAi => "3 · Standard without AI consent",
            Self::ShortClosedMonth => "4 · The month closed short",
            Self::FirstMonth => "5 · A first month",
            Self::Reminder => "6 · The 3rd-of-the-month reminder",
        }
    }

    fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.slug() == slug)
    }

    /// The two that carry the analysis, and so the only ones `--ai` concerns.
    const fn has_analysis(self) -> bool {
        matches!(self, Self::Pro | Self::ShortClosedMonth)
    }
}

/// Stands in for the analysis. Written by hand and labelled as such, so nobody mistakes a preview
/// for evidence that the model works.
const SAMPLE_ANALYSIS: &str = "[TEXTO DE MUESTRA] El 10,8 % de agosto no viene de ingresar más: los ingresos han quedado igual que en julio y lo que ha cambiado es que Alimentación subió 149 € y Transporte otros 64 €.
Alimentación lleva tres meses subiendo y ya se lleva el 27,6 % de lo que gastas. Tu presupuesto Compra del mes se queda corto desde septiembre, y va a repetirse.
Al ritmo de los últimos tres meses, tu objetivo llega a la meta en septiembre de 2027.";

/// Send every state of the monthly summary email to one inbox for review.
///
/// The report has more states than a screenshot shows (with and without the analysis, paying and
/// not, a month that closed short, a first month with nothing to compare against), and they only
/// differ in ways a real mail client shows. Built from a real account's figures, because the point
/// of looking is to catch what invented data hides. Nothing here logs a send or marks a summary
/// sent: it hands the mail straight to the mailer, so a preview never stops the real send.
// @parity command:email:monthly-summary-preview
#[command("email:monthly-summary-preview")]
pub async fn preview_monthly_summary(
    /// Where to send the previews
    email: String,
    /// The account whose real figures to build from (defaults to the press account)
    #[arg(long)]
    source: Option<String>,
    /// The closed month to report, as YYYY-MM (defaults to last month)
    #[arg(long)]
    month: Option<String>,
    /// Send this case only: pro, free, pro-without-ai, short-closed-month, first-month, reminder
    #[arg(long = "type")]
    case: Option<String>,
    /// Have the model write the analysis instead of using the sample text
    #[arg(long)]
    ai: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !email::is_valid(&email) {
        console.error(format!("Invalid email address: {email}"));
        return Ok(1);
    }
    let picked = match case.as_deref() {
        None => None,
        Some(slug) => match Case::from_slug(slug) {
            Some(case) => Some(case),
            None => {
                let slugs: Vec<&str> = Case::ALL.iter().map(|case| case.slug()).collect();
                console.error(format!("Unknown type: {slug}. Pick one of: {}.", slugs.join(", ")));
                return Ok(1);
            }
        },
    };
    let cases: Vec<Case> = Case::ALL
        .into_iter()
        .filter(|case| picked.is_none_or(|picked| picked == *case))
        .collect();
    let Some(mut user) = source_user(source.as_deref()).await? else {
        console.error("No source account found. Pass --source=<email>.");
        return Ok(1);
    };

    let month = closed_month(month.as_deref())?;
    let Some(summary) = summaries::freeze(&mut user, month, true).await? else {
        console.error(format!(
            "{} has nothing to report for {}.",
            user.email,
            year_month(month)
        ));
        return Ok(1);
    };
    console.info(format!("Building from {}, {}.", user.email, year_month(month)));

    // The email carries one card, but the report screen puts all of them up: a preview that drew
    // only the email's would leave the screen looking broken. In the reader's language, like the
    // real send, and keeping the earlier months: a look at a report must not cost a real reader the
    // pictures of their older ones.
    let language = user.preferred_locale().to_owned();
    let kinds: Vec<_> = std::iter::once(summary.card)
        .chain(card_picker::alternatives(&summary.payload, Some(summary.card)))
        .collect();
    card::warm(&summary, &kinds, &language, true).await;
    let card_url = card::primary_card_url(&summary, &language, true).await;
    if card_url.is_none() {
        console.warn("No card image: the renderer could not draw one, so the share block goes out without it.");
    }
    // One generation whichever cases go out, and none when no picked case carries an analysis.
    let analysis = if ai && cases.iter().any(|case| case.has_analysis()) {
        drafted_analysis(&user, &summary, console).await?
    } else {
        SAMPLE_ANALYSIS.to_owned()
    };

    let preview = Preview {
        user,
        summary,
        month,
        card_url,
        analysis,
    };
    for case in cases {
        match preview.send(case, &email).await {
            Ok(()) => console.line(format!("  ✓ {}", case.label())),
            Err(error) => console.error(format!("  ✗ {}: {error}", case.label())),
        }
    }

    console.new_line();
    console.info("Open http://localhost:8025 to read them.");

    Ok(0)
}

/// The model's analysis on `--ai`. Drafted rather than written: a stored one would reach the reader
/// in the real send later this month. Drafting also skips the plan and consent gates, which the
/// press account has neither of. An unreachable model or an empty answer falls back to the sample,
/// since an empty block would read as the locked one.
async fn drafted_analysis(user: &User, summary: &MonthlySummary, console: &mut Console) -> laravel::Result<String> {
    let drafted = match analysis::draft(summary, user).await {
        Ok(text) => text,
        Err(error) if error.downcast_ref::<AiError>().is_some_and(AiError::is_transient) => None,
        Err(error) => return Err(error),
    };
    if drafted.is_none() {
        console.warn("The model wrote nothing: falling back to the sample text.");
    }

    Ok(drafted.unwrap_or_else(|| SAMPLE_ANALYSIS.to_owned()))
}

/// What every case is built from.
struct Preview {
    user: User,
    summary: MonthlySummary,
    month: Date,
    card_url: Option<String>,
    /// The model's draft on `--ai`, the sample text otherwise.
    analysis: String,
}

impl Preview {
    /// Builds the case and sends it now rather than queueing it: queued, the mail would be rebuilt
    /// from the stored summary and the unsaved "incomplete" flag would disappear. Only the picked
    /// case does any work, so an unpicked one never freezes a month.
    async fn send(&self, case: Case, to: &str) -> laravel::Result<()> {
        if case == Case::Reminder {
            let last_day = laravel::config().section::<Window>().last_day;
            let reminder =
                MonthlySummaryReminderEmail::new(self.user.clone(), self.month, deadline(self.month, last_day))?;
            mail::to(to).send(reminder).await?;

            return Ok(());
        }

        let analysis = case.has_analysis().then(|| self.analysis.clone());
        let report = match case {
            Case::Free => {
                self.report(free_reader(&self.user).await?, self.summary.clone(), analysis)
                    .await?
            }
            Case::ShortClosedMonth => {
                let incomplete = MonthlySummary {
                    complete: false,
                    ..self.summary.clone()
                };
                self.report(self.user.clone(), incomplete, analysis).await?
            }
            Case::FirstMonth => self.first_month().await?,
            _ => self.report(self.user.clone(), self.summary.clone(), analysis).await?,
        };
        mail::to(to).send(report).await?;

        Ok(())
    }

    /// The report, Pro exactly when it carries the analysis, as every case here has it.
    async fn report(
        &self,
        reader: User,
        summary: MonthlySummary,
        analysis: Option<String>,
    ) -> laravel::Result<MonthlySummaryEmail> {
        let pro = analysis.is_some();

        MonthlySummaryEmail::new(reader, summary, analysis, self.card_url.clone(), pro, None).await
    }

    /// The reader's earliest month with anything in it: a genuine first month rather than a payload
    /// with its comparisons blanked out by hand.
    async fn first_month(&self) -> laravel::Result<MonthlySummaryEmail> {
        let earliest = Transaction::query()
            .filter(Transaction::user_id.eq(self.user.id) & Transaction::not_deleted())
            .min::<Date>(Transaction::transaction_date)
            .await?
            .unwrap_or(self.month);
        let mut user = self.user.clone();
        let summary = match summaries::freeze(&mut user, earliest, true).await? {
            Some(summary) => summary,
            None => summaries::find(&user, earliest)
                .await?
                .ok_or_else(|| laravel::Error::msg(format!("No summary for {}.", year_month(earliest))))?,
        };

        self.report(user, summary, None).await
    }
}

/// A local stand-in reader with no subscription, for the free-plan previews: the locked block's
/// button follows the plan, so it is shown against an account that holds none.
async fn free_reader(source: &User) -> laravel::Result<User> {
    const EMAIL: &str = "preview-free@whisper.test";
    if let Some(reader) = User::query()
        .filter(User::not_deleted() & User::email.eq(EMAIL))
        .first()
        .await?
    {
        return Ok(reader);
    }

    create!(User {
        name: "Preview (free plan)",
        email: EMAIL,
        password: laravel::str::random(32),
        locale: source.locale.clone(),
    })
    .await
}

async fn source_user(source: Option<&str>) -> laravel::Result<Option<User>> {
    if let Some(source) = source {
        return User::query()
            .filter(User::not_deleted() & User::email.eq(source))
            .first()
            .await;
    }

    let press = Accounts::current().await?.press_email;
    if let Some(press) = User::query()
        .filter(User::not_deleted() & User::email.eq(press))
        .first()
        .await?
    {
        return Ok(Some(press));
    }

    User::query()
        .filter(
            User::not_deleted()
                & User::onboarded_at.is_not_null()
                & User::transactions.exists_where(Transaction::not_deleted()),
        )
        .first()
        .await
}
