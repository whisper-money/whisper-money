//! The markdown mail views, one function per Blade view of the PHP app, in the reader's language.
//! The mailables and notifications fill them; `rust/tests/mail.rs` renders them against PHP's.

use laravel::time::civil::Date;

use super::inline_css;
use super::markdown::{ButtonColor, MarkdownMail, MedalCard, escape};
use crate::enums::{BudgetNotificationType, DunningStep};
use crate::locale::Translations;
use crate::support::dates::short_month_day;

/// `resources/views/mail/onboarding-import-link.blade.php`.
#[must_use]
pub fn onboarding_import_link(lines: &Translations, user_name: &str, url: &str, days: i64) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.get("Import your history from your computer"))
        .line(&lines.get("Hi :name,").replace(":name", user_name))
        .line(&lines.get("Here is the link you asked for. Open it on your computer, download your transactions from your bank's website, and drop the file in. We take you straight back to the account you were importing into."))
        .button(&lines.get("Import my transactions"), url, ButtonColor::Primary)
        .line(
            &lines
                .get("The link works for :days days and only for you: you may be asked to log in first.")
                .replace(":days", &days.to_string()),
        )
        .lines(&founders_signature(lines))
}

/// `resources/views/mail/verify-email.blade.php`.
#[must_use]
pub fn verify_email(lines: &Translations, user_name: &str, url: &str) -> MarkdownMail {
    let (markdown, text) = trouble_clicking(
        &escape(&lines.get("If you're having trouble clicking the \"Verify Email Address\" button, copy and paste the URL below into your web browser:")),
        url,
    );

    MarkdownMail::new()
        .heading(&lines.get("Verify your email, :name!").replace(":name", user_name))
        .line(&lines.get("Thanks for signing up — we just need you to verify your email address to get started."))
        .line(&lines.get("Once verified, you'll be able to start tracking your finances with full privacy."))
        .button(&lines.get("Verify Email Address"), url, ButtonColor::Primary)
        .line(&lines.get("If you didn't create a Whisper Money account, you can safely ignore this email."))
        .lines(&founders_signature(lines))
        .subcopy_in_body(&markdown, &text)
}

/// Laravel's `notifications::email` view as `Illuminate\Auth\Notifications\ResetPassword` fills it.
#[must_use]
pub fn reset_password(lines: &Translations, url: &str, expiry_minutes: i64) -> MarkdownMail {
    let action = lines.get("Reset Password");
    // `@lang()` echoes the sentence as it is, without escaping it.
    let (markdown, text) = trouble_clicking(
        &lines
            .get("If you're having trouble clicking the \":actionText\" button, copy and paste the URL below\ninto your web browser:")
            .replace(":actionText", &action),
        url,
    );

    MarkdownMail::new()
        .heading(&lines.get("Hello!"))
        .line(&lines.get("You are receiving this email because we received a password reset request for your account."))
        .button(&action, url, ButtonColor::Primary)
        .line(
            &lines
                .get("This password reset link will expire in :count minutes.")
                .replace(":count", &expiry_minutes.to_string()),
        )
        .line(&lines.get("If you did not request a password reset, no further action is required."))
        .lines(&[&lines.get("Regards,"), &laravel::config().app.name])
        .subcopy_slot(&markdown, &text)
}

/// What `mail.budget-notification` shows: the figures already formatted with `Money::format()`.
#[derive(Clone, Debug)]
pub struct BudgetNotice<'a> {
    pub kind: BudgetNotificationType,
    pub user_name: &'a str,
    pub budget_name: &'a str,
    pub budget_url: &'a str,
    pub settings_url: &'a str,
    pub transaction: Option<NoticeTransaction<'a>>,
    pub period: (Date, Date),
    pub spent: String,
    pub limit: Option<NoticeLimit>,
}

/// The transaction a new-transaction email is about.
#[derive(Clone, Debug)]
pub struct NoticeTransaction<'a> {
    pub description: &'a str,
    /// The owner's share of it.
    pub amount: String,
}

/// A limited budget's limit, and what is left of it or by how much it was passed.
#[derive(Clone, Debug)]
pub struct NoticeLimit {
    pub allocated: String,
    pub remaining: String,
    pub is_over: bool,
}

/// A row of a budget email's table. A `padded` label is written inside an `@if`, which pads it
/// with a space each side.
struct Row {
    label: String,
    value: String,
    padded: bool,
}

impl Row {
    fn new(label: String, value: String) -> Self {
        Self {
            label,
            value,
            padded: false,
        }
    }
}

/// `resources/views/mail/budget-notification.blade.php`, in `language`.
#[must_use]
pub fn budget_notification(lines: &Translations, language: &str, notice: &BudgetNotice<'_>) -> MarkdownMail {
    let greeting = match notice.kind {
        BudgetNotificationType::NewTransaction => "Hi :name, a new transaction was added to your budget:",
        BudgetNotificationType::CloseToLimit => {
            "Hi :name, this budget is getting close to its limit for the current period."
        }
        BudgetNotificationType::OverLimit => "Hi :name, this budget has gone over its limit for the current period.",
    };
    let mut mail = MarkdownMail::new()
        .heading(&lines.get(notice.kind.title()).replace(":budget", notice.budget_name))
        .line(&lines.get(greeting).replace(":name", notice.user_name));

    if let Some(transaction) = &notice.transaction {
        let shown = if transaction.description.is_empty() {
            lines.get("Transaction")
        } else {
            transaction.description.to_owned()
        };
        let amount = format!("**{}**", transaction.amount);
        mail = table(mail, lines.get("Transaction"), &[Row::new(shown, amount)]);
    }

    let (start, end) = notice.period;
    let period = format!(
        "{} – {}",
        short_month_day(start, language),
        short_month_day(end, language)
    );
    let mut rows = vec![
        Row::new(lines.get("Period"), period),
        Row::new(lines.get("Spent"), notice.spent.clone()),
    ];
    if let Some(limit) = &notice.limit {
        rows.push(Row::new(lines.get("Limit"), limit.allocated.clone()));
        rows.push(Row {
            label: lines.get(if limit.is_over { "Over by" } else { "Available" }),
            value: format!("**{}**", limit.remaining),
            padded: true,
        });
    }
    mail = table(mail, lines.get("Budget status"), &rows);

    let subcopy = lines
        .get("Don't want these emails? Manage notifications in [notification settings](:url).")
        .replace(":url", notice.settings_url);

    mail.button(&lines.get("View Budget"), notice.budget_url, ButtonColor::Primary)
        .lines(&founders_signature(lines))
        .subcopy_slot(&escape(&subcopy), &subcopy)
}

/// A two-column table with a titled first column and right-aligned values.
fn table(mail: MarkdownMail, title: String, rows: &[Row]) -> MarkdownMail {
    let row = |label: &str, value: &str, padded: bool| {
        if padded {
            format!("|  {label}  | {value} |")
        } else {
            format!("| {label} | {value} |")
        }
    };
    let mut markdown = vec![format!("| {} | |", escape(&title)), "| :--- | ---: |".to_owned()];
    let mut text = vec![format!("| {title} | |"), "| :--- | ---: |".to_owned()];
    for Row { label, value, padded } in rows {
        markdown.push(row(&escape(label), &escape(value), *padded));
        text.push(row(label, value, *padded));
    }

    mail.table(&markdown, &text)
}

/// The fine print under a button: the sentence, as the view writes it, then the link spelled out,
/// `<span class="break-all">[{{ $url }}]({{ $url }})</span>`; as markdown and as text.
fn trouble_clicking(sentence: &str, url: &str) -> (String, String) {
    let shown = url.replace("mailto:", "").replace("tel:", "");
    let markdown = format!(
        "{sentence} <span class=\"break-all\">[{}]({})</span>",
        escape(&shown),
        escape(url)
    );
    let text = format!("{} [{shown}]({url})", inline_css::decode(sentence));

    (markdown, text)
}

/// `Best,` and who it is from, under every mail the founders sign.
pub(crate) fn founders_signature(lines: &Translations) -> [String; 3] {
    signed_by(lines, "Álvaro & Víctor")
}

/// `Best,`, the founders in the order the view names them, and their title.
fn signed_by(lines: &Translations, founders: &str) -> [String; 3] {
    [
        lines.get("Best,"),
        lines.get(founders),
        lines.get("Founders of Whisper Money"),
    ]
}

/// What `mail.forecast-alert` shows: no amount and no account, only the month and how far it is.
#[derive(Clone, Debug)]
pub struct ForecastAlertNotice<'a> {
    /// The month with its year, as the reader writes it (`febrero de 2027`).
    pub month_with_year: &'a str,
    pub months_away: i64,
    pub below_minimum: bool,
    pub forecast_url: &'a str,
    pub notifications_url: &'a str,
}

/// `resources/views/mail/forecast-alert.blade.php`.
#[must_use]
pub fn forecast_alert(lines: &Translations, notice: &ForecastAlertNotice<'_>) -> MarkdownMail {
    const AHEAD: &str = "{0}We spotted it this month. Take a look when you can.|{1}We spotted it a month ahead. Take a look when you can.|[2,*]We spotted it :count months ahead. Take a look when you can.";
    const DISTANCE: &str = "{0}That is this month, so it is worth a look soon.|{1}That is about a month away, so you have time to sort it out.|[2,*]That is about :count months away, so you have plenty of time to sort it out.";
    let sentence = lines
        .get(if notice.below_minimum {
            "According to your planned transactions, one of your accounts could drop below the minimum you want to keep in it in **:month**."
        } else {
            "According to your planned transactions, one of your accounts could drop below zero in **:month**."
        })
        .replace(":month", notice.month_with_year);
    let distance = lines.choice(DISTANCE, notice.months_away, &[]);
    let steps = [
        lines.get("Plan a transfer from another of your accounts"),
        lines.get("Check that month's payments in case one has changed"),
        lines.get("Adjust the minimum you want to keep in that account"),
    ];
    let title = lines.get("What you can do");
    let panel_text = format!("**{title}**\n\n- {}\n- {}\n- {}", steps[0], steps[1], steps[2]);
    let panel_markdown = format!(
        "**{}**\n\n- {}\n- {}\n- {}",
        escape(&title),
        escape(&steps[0]),
        escape(&steps[1]),
        escape(&steps[2])
    );
    let subcopy = (
        lines.get("We only tell you when a new problem shows up, never twice about the same one."),
        lines.get("Manage forecast alerts"),
    );

    MarkdownMail::new()
        .preheader(&lines.choice(AHEAD, notice.months_away, &[]))
        .heading(&lines.get("Your forecast spotted a tight month"))
        .line(&lines.get("Hi,"))
        .line_pair(&sentence, &distance)
        .panel(&panel_markdown, &panel_text)
        .button(&lines.get("See my forecast"), notice.forecast_url, ButtonColor::Primary)
        .line(
            &lines.get(
                "For your privacy, this email includes no amounts or account names. All the details are in the app.",
            ),
        )
        .subcopy_slot(
            &format!(
                "{} [{}]({})",
                escape(&subcopy.0),
                escape(&subcopy.1),
                escape(notice.notifications_url)
            ),
            &format!("{} [{}]({})", subcopy.0, subcopy.1, notice.notifications_url),
        )
}

/// `resources/views/mail/drip/welcome.blade.php`, but its unsubscribe footer.
#[must_use]
pub fn drip_welcome(lines: &Translations, user_name: &str) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.line_with("Welcome to Whisper Money, :name!", &[("name", user_name)]))
        .line(&lines.get("Hi! We're Victor and Álvaro, the founders of Whisper Money. We wanted to personally welcome you and thank you for joining us."))
        .line(&lines.get("We built Whisper Money to help you truly understand your finances — without giving up your privacy to do it. Here's what you can look forward to:"))
        .subheading(&lines.get("Understand Your Finances"))
        .line(&lines.get("Get a clear picture of where your money goes every month. Track spending across all your accounts, spot patterns, and make sense of your financial life at a glance."))
        .subheading(&lines.get("Be Smart About Spending & Investing"))
        .line(&lines.get("Set budgets, track your goals, and see how your money is working for you. Whether you're cutting costs or growing your wealth, Whisper Money helps you make better decisions."))
        .subheading(&lines.get("Everything in One Place"))
        .line(&lines.get("Connect your bank accounts, savings, investments, and more — all in a single dashboard. No more switching between apps or losing track of accounts."))
        .subheading(&lines.get("Private by Design"))
        .line(&lines.get("Your financial data belongs to you — not us, not advertisers, not anyone else:"))
        .bullets(&[
            lines.get("**Connect your banks** via Open Banking or import from CSV — your choice"),
            lines.get("**Your data stays yours** — never sold or shared with advertisers"),
            lines.get("**No middlemen** — we don't sell insights about your habits"),
            lines.get("**You're always in control** — export or delete your data anytime"),
        ])
        .spacer("40px")
        .line(&lines.get("If you have any questions or run into any issues, **just reply to this email**. We personally read every message and we're here to help!"))
        .line(&lines.get("Thanks for giving Whisper Money a try. It means a lot to us."))
        .lines(&founders_signature(lines))
}

/// `resources/views/mail/drip/onboarding-reminder.blade.php`, but its unsubscribe footer.
#[must_use]
pub fn drip_onboarding_reminder(lines: &Translations, user_name: &str, onboarding_url: &str) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.line_with("Hey :name, is everything okay?", &[("name", user_name)]))
        .line(&lines.get("Hi! We're Victor and Álvaro, the founders of Whisper Money. We noticed you signed up but haven't completed your setup yet. We wanted to check in personally and see if something went wrong or if you need any help."))
        .line(&lines.get("We know setting up a new app can be overwhelming, and we want to make sure you have everything you need to get started."))
        .subheading(&lines.get("Common Questions"))
        .bold_line_pair(
            &lines.get("Not sure how to import transactions?"),
            &lines.get("We support CSV imports from most banks. Just export your transactions and upload them - it takes less than a minute. If your bank format is different, just let us know and we can help."),
        )
        .bold_line_pair(
            &lines.get("Want to connect your bank directly?"),
            &lines.get("We support Open Banking connections so your transactions sync automatically. Head to Connections to get started."),
        )
        .bold_line_pair(
            &lines.get("Something not working?"),
            &lines.get("Just reply to this email and let us know what's happening. We personally read every response and will help you get started."),
        )
        .button(&lines.get("Continue Setup"), onboarding_url, ButtonColor::Primary)
        .line(&lines.get("Looking forward to hearing from you! And if you decide Whisper Money isn't for you, that's totally fine - but we'd love to know why so we can improve."))
        .lines(&founders_signature(lines))
}

/// `resources/views/mail/drip/import-help.blade.php`, but its unsubscribe footer.
#[must_use]
pub fn drip_import_help(lines: &Translations, user_name: &str, dashboard_url: &str) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.line_with("Need help importing your transactions, :name?", &[("name", user_name)]))
        .line(&lines.get("Hi! It's Victor and Álvaro, the founders of Whisper Money. We noticed you've completed your setup but haven't imported any transactions yet. Let us help you get started!"))
        .subheading(&lines.get("How to Import Your Transactions"))
        .bold_line_pair(
            &lines.get("Step 1: Export from your bank"),
            &lines.get("Log into your bank's website and look for \"Export\" or \"Download transactions\". Choose CSV format if available."),
        )
        .bold_line_pair(
            &lines.get("Step 2: Upload to Whisper Money"),
            &lines.get("Go to your dashboard and click \"Import Transactions\". Select your CSV file and we'll map the columns automatically."),
        )
        .bold_line_pair(
            &lines.get("Step 3: Review and confirm"),
            &lines.get("Check that everything looks correct and click \"Import\". Your transactions are stored securely and never sold or shared with advertisers."),
        )
        .subheading(&lines.get("Prefer to Connect Your Bank?"))
        .line(&lines.get("We also support Open Banking connections so your transactions sync automatically. Head to Connections to link your bank directly."))
        .subheading(&lines.get("Prefer to Start Fresh?"))
        .line(&lines.get("You can also manually add transactions and account balances. Some users prefer to start tracking from today rather than importing history - that's totally fine! Do whatever works best for you."))
        .button(&lines.get("Go to Dashboard"), dashboard_url, ButtonColor::Primary)
        .line(&lines.get("If you're having trouble with the import or need help with your specific bank's format, just reply to this email. We personally handle support and we're happy to help you figure it out."))
        .line(&lines.get("Thanks for giving Whisper Money a try!"))
        .lines(&founders_signature(lines))
}

/// `resources/views/mail/drip/feedback.blade.php`, but its unsubscribe footer.
#[must_use]
pub fn drip_feedback(lines: &Translations, user_name: &str) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.line_with("How's it going, :name?", &[("name", user_name)]))
        .line(&lines.get("Hi! It's Victor and Álvaro here, the founders of Whisper Money. You've been using the app for a few days now, and we'd love to hear how it's working for you."))
        .subheading(&lines.get("A Few Quick Questions"))
        .bullets(&[
            lines.get("Is the app meeting your expectations?"),
            lines.get("Is there anything confusing or frustrating?"),
            lines.get("What features would make Whisper Money more useful for you?"),
        ])
        .line(&lines.get("As the founders, your feedback directly shapes what we build next. We personally read every response and take your suggestions seriously. When you subscribe, you're not just supporting some big corporation - you're helping us continue building something we're passionate about."))
        .subheading(&lines.get("Help Us Improve"))
        .line(&lines.get("Whether it's a bug you've found, a feature you'd love to see, or just general thoughts - we want to hear it all. This is our project, and we care deeply about making it work well for you."))
        .line(&lines.get("Just reply to this email with your feedback. No surveys, no forms, just a direct conversation with us."))
        .line(&lines.get("Thanks for being part of Whisper Money. It really means a lot."))
        .lines(&founders_signature(lines))
}

/// `resources/views/mail/drip/promo-code.blade.php`, but its unsubscribe footer.
#[must_use]
pub fn drip_promo_code(lines: &Translations, user_name: &str, promo_code: &str, subscribe_url: &str) -> MarkdownMail {
    let offer = lines.line_with(
        "Use code **:code** to get **80% off** your first period (monthly or yearly!)",
        &[("code", promo_code)],
    );

    MarkdownMail::new()
        .heading(&lines.line_with("Welcome aboard, :name!", &[("name", user_name)]))
        .line(&lines.get("Hi! It's Victor and Álvaro, the founders of Whisper Money. We see you've already started importing your transactions - that's awesome! You're well on your way to taking control of your finances while keeping your data private."))
        .subheading(&lines.get("A Special Offer for You"))
        .line(&lines.get("As one of our early users, we want to offer you a special founder's discount. When you subscribe, you're not just getting a great app - you're directly supporting us as we continue building Whisper Money. Every subscription helps us keep the lights on and build features you actually want."))
        .panel(&escape(&offer), &offer)
        .line(&lines.get("This gives you full access to all Whisper Money features:"))
        .bullets(&[
            lines.get("Unlimited transaction imports"),
            lines.get("Automated categorization rules"),
            lines.get("Multiple account tracking"),
            lines.get("Your data stays yours—never sold or shared with advertisers"),
        ])
        .button(&lines.get("Claim Your Discount"), subscribe_url, ButtonColor::Primary)
        .line(&lines.get("This code won't last forever, but more importantly, your support means the world to us. As the founders, every subscriber helps us continue building something we're passionate about."))
        .line(&lines.get("Thanks for being part of this journey with us!"))
        .lines(&founders_signature(lines))
}

/// `resources/views/mail/drip/paywall-follow-up.blade.php`, but its unsubscribe footer.
#[must_use]
pub fn drip_paywall_follow_up(lines: &Translations, user_name: &str) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.line_with("Hey :name, what held you back?", &[("name", user_name)]))
        .line(&lines.get("Hi! It's Víctor and Álvaro, the founders of Whisper Money. You finished setting up your account yesterday and saw our plans, but didn't end up subscribing. We wanted to reach out personally to understand why."))
        .line(&lines.get("Was it the price? Were you missing a feature? Did something feel confusing or not quite work the way you expected? Honestly, any reason helps us."))
        .line(&lines.get("Just hit reply and tell us in a line or two. There's no form and no survey - your message comes straight to us, and we read and answer every single one."))
        .line(&lines.get("Whatever the reason, knowing it makes Whisper Money better for everyone. Thank you for giving it a try."))
        .lines(&founders_signature(lines))
}

/// `mail.drip.inactive-no-bank`: a week since the last visit, with no bank connected.
#[must_use]
pub fn drip_inactive_no_bank(
    lines: &Translations,
    user_name: &str,
    connect_url: &str,
    dashboard_url: &str,
    settings_url: &str,
) -> MarkdownMail {
    let (connect_heading, connect_line, connect_label) = (
        lines.get("Or connect your bank"),
        lines.get("Your transactions then arrive on their own, every day, and we email you a summary when they do."),
        lines.get("Connect a bank"),
    );
    let subcopy = lines.line_with(
        "Don't want these emails? Manage notifications in [notification settings](:url).",
        &[("url", settings_url)],
    );

    MarkdownMail::new()
        .heading(&lines.line_with("Your numbers are a week out of date, :name", &[("name", user_name)]))
        .line(&lines.get("Hi! It's Víctor and Álvaro, the founders of Whisper Money. It's been a week since you last stopped by, and nothing has arrived on its own in the meantime: you have no bank connected, so nothing syncs in the background. Whatever Whisper Money is showing you right now is a week old."))
        .line(&lines.get("There are two ways to fix that, and both take a couple of minutes."))
        .bold_line_pair(
            &lines.get("Import a CSV"),
            &lines.get("Export the transactions from your bank, then upload the file from your dashboard. We map the columns for you, and it works with most banks."),
        )
        .paragraph(
            &format!(
                "**{}**\n{} [{}]({connect_url})",
                escape(&connect_heading),
                escape(&connect_line),
                escape(&connect_label)
            ),
            &format!("**{connect_heading}**\n{connect_line} [{connect_label}]({connect_url})"),
        )
        .button(&lines.get("Go to Dashboard"), dashboard_url, ButtonColor::Primary)
        .line(&lines.get("If something got in the way, your bank is missing, the import failed, or Whisper Money just is not what you were looking for, reply to this email and tell us. We read every reply ourselves."))
        .lines(&signed_by(lines, "Víctor & Álvaro"))
        .subcopy_slot(&escape(&subcopy), &subcopy)
}

/// What came in while the reader was away, already written out: `InactiveBankedEmail`'s lines.
#[derive(Clone, Debug)]
pub struct WhileAway {
    pub new_transactions: String,
    pub uncategorized: String,
    pub spending: Option<String>,
}

/// `mail.drip.inactive-banked`: two weeks since the last visit, with a bank connected. It leads
/// with what synced in the meantime or, when nothing did, with the connection that explains it.
/// The marketing footer is the caller's.
#[must_use]
pub fn drip_inactive_banked(
    lines: &Translations,
    user_name: &str,
    while_away: Option<&WhileAway>,
    transactions_url: &str,
    connections_url: &str,
) -> MarkdownMail {
    let mail = match while_away {
        Some(while_away) => {
            let mut items = vec![while_away.new_transactions.as_str(), while_away.uncategorized.as_str()];
            items.extend(while_away.spending.as_deref());

            MarkdownMail::new()
                .heading(&lines.line_with("While you were away, :name", &[("name", user_name)]))
                .line(&lines.get("Hi! It's Víctor and Álvaro, the founders of Whisper Money. You have not stopped by in two weeks, but your bank kept syncing in the background. Here is what you missed."))
                .bullets(&items)
                .button(&lines.get("See What Came In"), transactions_url, ButtonColor::Primary)
        }
        None => MarkdownMail::new()
            .heading(&lines.line_with("Your bank has gone quiet, :name", &[("name", user_name)]))
            .line(&lines.get("Hi! It's Víctor and Álvaro, the founders of Whisper Money. You have not stopped by in two weeks, and in that time not a single transaction has synced from your bank. That usually means the connection needs renewing: banks only let us sync for a limited time."))
            .line(&lines.get("Reconnecting takes a couple of minutes, and everything you missed is synced in again."))
            .button(&lines.get("Check My Connections"), connections_url, ButtonColor::Primary),
    };

    mail.line(&lines.get("If something is not working the way you expected, reply to this email and tell us. We read every reply ourselves."))
        .lines(&signed_by(lines, "Víctor & Álvaro"))
}

/// `mail.drip.connection-expiring`: the bank consent runs out within the week.
#[must_use]
pub fn drip_connection_expiring(
    lines: &Translations,
    user_name: &str,
    provider: &str,
    expires_on: &str,
    reconnect_url: &str,
) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.line_with("Renew your :provider connection", &[("provider", provider)]))
        .line(&lines.line_with("Hi :name,", &[("name", user_name)]))
        .line(&lines.line_with(
            "Banks only let us sync for a limited time, and the permission you gave us for :provider runs out on :date. Once it does, new transactions stop arriving until you renew it.",
            &[("provider", provider), ("date", expires_on)],
        ))
        .line(&lines.get("You can renew it right now, before it runs out, and nothing will stop syncing. It takes the same two minutes as connecting the bank did."))
        .button(&lines.get("Renew Connection"), reconnect_url, ButtonColor::Primary)
        .line(&lines.line_with(
            "If the button does not work, open Connections in Whisper Money and reconnect :provider from there.",
            &[("provider", provider)],
        ))
        .lines(&founders_signature(lines))
}

/// A bank that stopped syncing, as the reminder to reconnect it tells of it.
pub struct BankToReconnect<'a> {
    pub provider: &'a str,
    pub broken_on: String,
    pub is_expired: bool,
    pub reconnects_from_email: bool,
    pub url: String,
}

/// `mail.drip.bank-reconnect`.
#[must_use]
pub fn drip_bank_reconnect(
    lines: &Translations,
    user_name: &str,
    heading: &str,
    banks: &[BankToReconnect<'_>],
) -> MarkdownMail {
    let mut mail = MarkdownMail::new()
        .heading(heading)
        .line(&lines.line_with("Hi :name,", &[("name", user_name)]));
    for bank in banks {
        let what_happened = if bank.is_expired {
            "The permission you gave us to read :provider ran out on :date, and since then no new transactions have arrived from it."
        } else {
            ":provider stopped answering our requests on :date, and since then no new transactions have arrived from it."
        };
        let button = if bank.reconnects_from_email {
            "Reconnect :provider"
        } else {
            "Review :provider"
        };
        mail = mail
            .line(&lines.line_with(what_happened, &[("provider", bank.provider), ("date", &bank.broken_on)]))
            .button(
                &lines.line_with(button, &[("provider", bank.provider)]),
                &bank.url,
                ButtonColor::Primary,
            );
    }

    mail.line(&lines.get("Your balances and reports are missing everything that happened since then. Reconnecting takes a couple of minutes, and the next sync brings in the transactions you missed, as far back as your bank allows."))
        .line(&lines.get("If something is not working when you try, just reply to this email and we will help you."))
        .lines(&founders_signature(lines))
}

/// What the two emails about a payment that failed say of it.
#[derive(Clone, Debug)]
pub struct DunningNotice<'a> {
    pub user_name: &'a str,
    pub amount: String,
    pub plan_name: String,
    pub is_first_charge_after_trial: bool,
    pub step: DunningStep,
}

impl DunningNotice<'_> {
    /// The email's heading and its opening line, which quotes the amount and the plan.
    fn opening(&self, lines: &Translations, heading: &str, line: &str) -> MarkdownMail {
        MarkdownMail::new()
            .heading(&lines.line_with(heading, &[("name", self.user_name)]))
            .line(&lines.line_with(line, &[("amount", &self.amount), ("plan", &self.plan_name)]))
    }
}

/// `mail.drip.payment-failed`: the card was declined, and `update_payment_url` takes another.
#[must_use]
pub fn drip_payment_failed(lines: &Translations, notice: &DunningNotice<'_>, update_payment_url: &str) -> MarkdownMail {
    let mail = match notice.step {
        DunningStep::FinalNotice => notice.opening(
            lines,
            "Last notice about your payment, :name",
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. This is our last reminder: we still couldn't charge :amount for your :plan. We'll make the last attempts in the coming days, and if those fail too, your subscription will be canceled and bank sync and AI categorization will stop. Everything you've imported stays yours.",
        ),
        DunningStep::Reminder | DunningStep::SecondReminder => notice.opening(
            lines,
            "Your payment is still pending, :name",
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. We still haven't been able to charge :amount for your :plan. We'll keep trying for a while longer, and you keep full access in the meantime.",
        ),
        DunningStep::First => {
            let (heading, line) = if notice.is_first_charge_after_trial {
                (
                    "Your first payment didn't go through, :name",
                    "Hi! It's Víctor and Álvaro, the founders of Whisper Money. Your free trial has ended, and when we tried to charge the first payment of :amount for your :plan, your bank declined the card.",
                )
            } else {
                (
                    "Your payment didn't go through, :name",
                    "Hi! It's Víctor and Álvaro, the founders of Whisper Money. We tried to charge :amount for your :plan, and your bank declined the card.",
                )
            };
            notice
                .opening(lines, heading, line)
                .line(&lines.get("It happens, usually because of a temporary limit or not enough funds on the day. We will try again automatically over the coming days, and you keep full access to Whisper Money in the meantime."))
        }
    };
    let mail = mail
        .line(&lines.get("Card changed or about to? Update your payment method and we'll use it for the next attempt."))
        .button(
            &lines.get("Update payment method"),
            update_payment_url,
            ButtonColor::Primary,
        );
    let mail =
        if notice.step == DunningStep::FinalNotice {
            mail
        } else {
            mail.line(&lines.get(
                "Already sorted it out with your bank? Then there is nothing to do: the next retry will go through.",
            ))
        };

    dunning_closing(mail, lines)
}

/// `mail.drip.payment-action-required`: the bank holds the payment until it is confirmed at
/// `confirm_url`.
#[must_use]
pub fn drip_payment_action_required(
    lines: &Translations,
    notice: &DunningNotice<'_>,
    confirm_url: &str,
) -> MarkdownMail {
    let mail = match notice.step {
        DunningStep::FinalNotice => notice.opening(
            lines,
            "Last notice: your payment still needs confirming, :name",
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. This is our last reminder: the payment of :amount for your :plan still needs your confirmation. If it isn't confirmed in the coming days, your subscription will be canceled and bank sync and AI categorization will stop. Everything you've imported stays yours.",
        ),
        DunningStep::Reminder | DunningStep::SecondReminder => notice.opening(
            lines,
            "Your payment is still waiting for you, :name",
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. The payment of :amount for your :plan still needs your confirmation. Until your bank gets it, the payment can't go through, and retrying on our side won't change that.",
        ),
        DunningStep::First => {
            let line = if notice.is_first_charge_after_trial {
                "Hi! It's Víctor and Álvaro, the founders of Whisper Money. Your free trial has ended, and your bank wants you to confirm the first payment of :amount for your :plan before it goes through."
            } else {
                "Hi! It's Víctor and Álvaro, the founders of Whisper Money. Your bank wants you to confirm the payment of :amount for your :plan before it goes through."
            };
            notice
                .opening(lines, "Your bank needs you to confirm a payment, :name", line)
                .line(&lines.get("It's a security check (3D Secure) that only you can complete, so we can't retry it for you. You keep full access to Whisper Money in the meantime."))
        }
    };

    dunning_closing(
        mail.line(&lines.get("It takes a minute: open the link and approve the payment in your banking app or with the code your bank sends you."))
            .button(&lines.get("Confirm payment"), confirm_url, ButtonColor::Primary),
        lines,
    )
}

fn dunning_closing(mail: MarkdownMail, lines: &Translations) -> MarkdownMail {
    mail.line(
        &lines
            .get("If something isn't working for you, reply to this email and tell us. We read every reply ourselves."),
    )
    .lines(&signed_by(lines, "Víctor & Álvaro"))
}

/// What `mail.drip.trial-ending` shows.
#[derive(Clone, Debug)]
pub struct TrialEnding<'a> {
    pub user_name: &'a str,
    /// The day the trial ends, written out.
    pub date: &'a str,
    /// The first charge, when it is known.
    pub amount: Option<&'a str>,
    /// How many movements the bank brought in, written out, when they are enough to say.
    pub synced: Option<String>,
    /// How many of those carry a category; left out at zero.
    pub categorized_percent: i64,
    pub app_url: &'a str,
    pub portal_url: &'a str,
}

/// `mail.drip.trial-ending`.
#[must_use]
pub fn drip_trial_ending(lines: &Translations, trial: &TrialEnding<'_>) -> MarkdownMail {
    let date = [("date", trial.date)];
    let choice = |title: &str, line: &str| (lines.get(title), lines.get(line));
    let charge = match trial.amount {
        Some(amount) => lines.line_with(
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. A quick heads-up so nothing catches you by surprise: your free trial ends on :date, and we'll charge :amount to the card you signed up with.",
            &[("date", trial.date), ("amount", amount)],
        ),
        None => lines.line_with(
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. A quick heads-up so nothing catches you by surprise: your free trial ends on :date, and that day we'll charge your plan to the card you signed up with.",
            &date,
        ),
    };
    let mut mail = MarkdownMail::new()
        .heading(&lines.line_with(
            "Your free trial ends on :date, :name",
            &[("date", trial.date), ("name", trial.user_name)],
        ))
        .line(&charge);
    if let Some(synced) = &trial.synced {
        let title = lines.get("In your trial so far");
        let mut done = vec![lines.line_with(":count transactions synced from your bank", &[("count", synced)])];
        if trial.categorized_percent > 0 {
            done.push(lines.line_with(
                ":percent% of them sorted into a category",
                &[("percent", &trial.categorized_percent.to_string())],
            ));
        }
        mail = mail
            .paragraph(&format!("**{}**", escape(&title)), &format!("**{title}**"))
            .bullets(&done);
    }
    for (title, line) in [
        choice(
            "If you keep it",
            "Your bank keeps syncing and new transactions arrive sorted.",
        ),
        choice(
            "If you cancel",
            "You are not charged. Everything you imported stays yours; syncing and the AI stop.",
        ),
    ] {
        mail = mail.paragraph(
            &format!("**{}** — {}", escape(&title), escape(&line)),
            &format!("**{title}** — {line}"),
        );
    }
    let change = lines.get("Change or cancel your plan");
    let before = lines.line_with(
        "Cancel before :date and you will not be charged anything at all.",
        &date,
    );

    mail.line(&lines.get("If you want to carry on, there is nothing to do. Just make sure the card has enough on it that day: a first charge that gets declined is by far the most common reason an account ends up cut off, and we would rather you never find out that way."))
        .button(&lines.get("Open Whisper Money"), trial.app_url, ButtonColor::Primary)
        .paragraph(
            &format!("[{}]({}) · {}", escape(&change), escape(trial.portal_url), escape(&before)),
            &format!("[{change}]({}) · {before}", trial.portal_url),
        )
        .line(&lines.get("If something didn't work for you, or you're not sure Whisper Money is worth it yet, reply to this email and tell us. We read every reply ourselves."))
        .lines(&signed_by(lines, "Víctor & Álvaro"))
}

/// `mail.drip.trial-ending-canceled`: `set_up` is what the reader has in the app, a line each, and
/// `extension` the days of trial still on offer and where to take them.
#[must_use]
pub fn drip_trial_ending_canceled(
    lines: &Translations,
    user_name: &str,
    date: &str,
    set_up: &[String],
    keep_url: &str,
    extension: Option<(i64, &str)>,
) -> MarkdownMail {
    let on = [("date", date)];
    let mut mail = MarkdownMail::new()
        .heading(&lines.line_with(
            "Your Standard trial ends on :date, :name",
            &[("date", date), ("name", user_name)],
        ))
        .line(&lines.line_with("Hi! It's Víctor and Álvaro, the founders of Whisper Money. You canceled your plan, so you won't be charged anything. We just wanted you to know what happens on :date, when your trial ends.", &on))
        .line(&lines.get("From that day, bank sync, AI categorization and the rest of Standard stop. Your transactions no longer arrive on their own."));
    if !set_up.is_empty() {
        mail = mail
            .line(&lines.get("Here's what you've set up so far, and it stays yours:"))
            .bullets(set_up);
    }
    mail = mail
        .line(&lines.line_with("If you canceled just to be safe, the button below takes you to your billing page, where one click keeps Standard. Your first charge would then be on :date.", &on))
        .button(&lines.get("Keep my plan"), keep_url, ButtonColor::Primary);
    if let Some((days, url)) = extension {
        let days = days.to_string();
        let days = [("days", days.as_str())];
        mail = mail
            .line(&lines.line_with("Need more time to try it? We can give you :days more days of trial and keep your plan: your first charge would then move to the end of those days. You can still cancel before then.", &days))
            .button(
                &lines.line_with("Give me :days more days and keep my plan", &days),
                url,
                ButtonColor::Primary,
            );
    }

    billing_closing(mail, lines)
}

/// `mail.drip.annual-renewal`: `recap` is what the year left in the app, a line each.
#[must_use]
pub fn drip_annual_renewal(
    lines: &Translations,
    user_name: &str,
    date: &str,
    amount: &str,
    recap: &[String],
    billing_url: &str,
) -> MarkdownMail {
    let mut mail = MarkdownMail::new()
        .heading(&lines.line_with("Your annual plan renews soon, :name", &[("name", user_name)]))
        .line(&lines.line_with(
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. A quick heads-up so nothing catches you by surprise: your annual plan renews on :date, and we'll charge :amount to your saved payment method.",
            &[("date", date), ("amount", amount)],
        ));
    if !recap.is_empty() {
        mail = mail
            .subheading(&lines.get("Your year with Whisper Money"))
            .line(&lines.get("Here's what you've built in Whisper Money so far:"))
            .bullets(recap);
    }

    dunning_closing(
        mail.line(&lines.line_with(
            "If you want to carry on, there is nothing to do. To change your plan, update your card or cancel, head to your billing settings before :date.",
            &[("date", date)],
        ))
        .button(&lines.get("Manage billing"), billing_url, ButtonColor::Primary),
        lines,
    )
}

/// `mail.drip.subscription-resuming`.
#[must_use]
pub fn drip_subscription_resuming(
    lines: &Translations,
    user_name: &str,
    date: &str,
    amount: Option<&str>,
    billing_url: &str,
) -> MarkdownMail {
    let charge = match amount {
        Some(amount) => lines.line_with(
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. You paused your plan, and the pause ends on :date. That day Standard comes back on its own, and we'll charge :amount to your card.",
            &[("date", date), ("amount", amount)],
        ),
        None => lines.line_with(
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. You paused your plan, and the pause ends on :date. That day Standard comes back on its own, and we'll charge your plan to your card.",
            &[("date", date)],
        ),
    };

    billing_closing(
        MarkdownMail::new()
            .heading(&lines.line_with(
                "Your plan resumes on :date, :name",
                &[("date", date), ("name", user_name)],
            ))
            .line(&charge)
            .line(&lines.get("Bank sync picks up where it left off, and everything you set up is still there."))
            .line(&lines.line_with(
                "If you would rather not carry on, you can cancel from your billing page before :date and nothing will be charged.",
                &[("date", date)],
            ))
            .button(&lines.get("Manage my plan"), billing_url, ButtonColor::Primary),
        lines,
    )
}

fn billing_closing(mail: MarkdownMail, lines: &Translations) -> MarkdownMail {
    mail.line(
        &lines.get("If something didn't work for you, reply to this email and tell us. We read every reply ourselves."),
    )
    .lines(&signed_by(lines, "Víctor & Álvaro"))
}

/// `mail.drip.subscription-cancelled`.
#[must_use]
pub fn drip_subscription_cancelled(lines: &Translations, user_name: &str, subscribe_url: &str) -> MarkdownMail {
    let offer = lines.get("Use code **COMEBACK30** to get **30% off** all current and future payments - works for both monthly and yearly subscriptions.");

    MarkdownMail::new()
        .heading(&lines.line_with("We're sorry to see you go, :name", &[("name", user_name)]))
        .line(&lines.get("Hi! It's Victor and Álvaro, the founders of Whisper Money. We noticed you've cancelled your subscription, and we wanted to reach out personally."))
        .line(&lines.get("First, thank you for giving Whisper Money a try. We hope it helped you get a better handle on your finances while keeping your data private."))
        .subheading(&lines.get("Before you go..."))
        .line(&lines.get("If there's anything that didn't work well for you, or if you have suggestions for improvement, we'd genuinely love to hear about it. As the founders, your feedback is invaluable in making Whisper Money better."))
        .line(&lines.get("If you'd like to come back, here's a special offer just for you:"))
        .panel(&escape(&offer), &offer)
        .button(&lines.get("Reactivate Your Subscription"), subscribe_url, ButtonColor::Primary)
        .line(&lines.get("Your data and settings will be preserved, so you can pick up right where you left off."))
        .line(&lines.get("If you have any questions or just want to chat, simply reply to this email. We read and respond to every message personally."))
        .line(&lines.get("Thanks again for being part of this journey!"))
        .lines(&founders_signature(lines))
}

/// `mail.drip.what-was-missing`, between the opening and the thanks of the email that asks.
#[must_use]
pub fn drip_what_was_missing(lines: &Translations, user_name: &str, intro: &str, thanks: &str) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.line_with("Hey :name, what was missing?", &[("name", user_name)]))
        .line(&lines.get(intro))
        .line(&lines.get("Was there a feature you needed? Did something not work the way you expected? Was it the price? Any reason helps us, even a short one."))
        .line(&lines.get("Just reply to this email and tell us in a line or two. It comes straight to our inbox, and we read and answer every message ourselves."))
        .line(&lines.get(thanks))
        .lines(&founders_signature(lines))
}

/// What `mail.monthly-savings-goal-reminder` shows: how far along each goal is, never an amount.
#[derive(Clone, Debug)]
pub struct SavingsGoalReminder<'a> {
    pub user_name: &'a str,
    /// The month's name, as the reader writes it (`octubre`).
    pub month_name: &'a str,
    pub days_left: i64,
    /// Each goal behind, with how far along it is in whole percent.
    pub goals: &'a [(String, i64)],
    pub goals_url: &'a str,
    pub settings_url: &'a str,
}

/// `resources/views/mail/monthly-savings-goal-reminder.blade.php`.
#[must_use]
pub fn monthly_savings_goal_reminder(lines: &Translations, reminder: &SavingsGoalReminder<'_>) -> MarkdownMail {
    let days = reminder.days_left.to_string();
    let count = i64::try_from(reminder.goals.len()).unwrap_or(i64::MAX);
    let goals: Vec<String> = reminder
        .goals
        .iter()
        .map(|(name, percent)| {
            lines.line_with(
                "**:goal**: you are at :percent% of it.",
                &[("goal", name), ("percent", &percent.to_string())],
            )
        })
        .collect();
    let subcopy = lines.line_with(
        "You can turn this reminder off on each goal or in [notification settings](:url).",
        &[("url", reminder.settings_url)],
    );

    MarkdownMail::new()
        .heading(&lines.choice(
            "{1}1 day left in :month|[2,*]:days days left in :month",
            reminder.days_left,
            &[("days", &days), ("month", reminder.month_name)],
        ))
        .line(&lines.choice(
            "{1}Hi :name, this monthly goal is still short of its :month target:|[2,*]Hi :name, these monthly goals are still short of their :month target:",
            count,
            &[("name", reminder.user_name), ("month", reminder.month_name)],
        ))
        .bullets(&goals)
        .button(&lines.get("View your goals"), reminder.goals_url, ButtonColor::Primary)
        .lines(&founders_signature(lines))
        .subcopy_slot(&escape(&subcopy), &subcopy)
}

/// One medal in `mail.drip.achievements`: its name, the milestone it stands for, its tier, and its
/// picture when it has one.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MedalLine {
    pub name: String,
    pub milestone: Option<String>,
    pub rarity: String,
    pub picture: Option<MedalPicture>,
}

/// A medal's card riding inside the message: the content ID the HTML names it by, the file name
/// it is attached under, and where it is kept on the cards disk.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct MedalPicture {
    pub content_id: String,
    pub file_name: String,
    pub path: String,
}

/// `mail.drip.achievements`: the day's medals, as pictures first and then as a list, which is
/// also what a reader whose client blocks images gets.
#[must_use]
pub fn drip_achievements(
    lines: &Translations,
    user_name: &str,
    medals: &[MedalLine],
    progress_url: &str,
    unsubscribe_url: &str,
) -> MarkdownMail {
    let count = i64::try_from(medals.len()).unwrap_or(i64::MAX);
    let cards: Vec<MedalCard<'_>> = medals
        .iter()
        .filter_map(|medal| {
            Some(MedalCard {
                content_id: &medal.picture.as_ref()?.content_id,
                name: &medal.name,
            })
        })
        .collect();
    let (list, list_text): (Vec<String>, Vec<String>) = medals
        .iter()
        .map(|medal| {
            let title = match &medal.milestone {
                Some(milestone) => format!("{} {milestone}", medal.name),
                None => medal.name.clone(),
            };
            (
                format!("- **{}** — {}", escape(&title), escape(&medal.rarity)),
                format!("- **{title}** — {}", medal.rarity),
            )
        })
        .unzip();
    let unsubscribe = lines.get("Turn achievement emails off");

    MarkdownMail::new()
        .heading(&lines.choice(
            "{1}You unlocked an achievement|[2,*]You unlocked :count achievements",
            count,
            &[("count", &count.to_string())],
        ))
        .line(&lines.line_with("Hi :name,", &[("name", user_name)]))
        .line(&lines.choice(
            "{1}Your money crossed a line worth marking.|[2,*]Your money crossed a few lines worth marking.",
            count,
            &[],
        ))
        .medals(&cards)
        .paragraph(&list.join("\n"), &list_text.join("\n"))
        .button(&lines.get("See your progress"), progress_url, ButtonColor::Primary)
        .line(&lines.get("Every milestone is dated when it actually happened, so the screen reads as your history rather than as today."))
        .line("Víctor")
        .subcopy_slot(
            &format!("<a href=\"{}\">{}</a>", escape(unsubscribe_url), escape(&unsubscribe)),
            &unsubscribe,
        )
}

/// `mail.user-emails-report`: the monthly export of every active reader's address, for the owners.
#[must_use]
pub fn user_emails_report(user_count: usize) -> MarkdownMail {
    MarkdownMail::new()
        .heading("Monthly user emails export")
        .line("The attached CSV lists the email address of every active (non-deleted) user.")
        .paragraph(&format!("**Users:** {user_count}"), &format!("**Users:** {user_count}"))
        .lines(&["Thanks,", &laravel::config().app.name])
}
