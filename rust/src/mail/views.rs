//! The markdown mail views, one function per Blade view of the PHP app, in the reader's language.
//! The mailables and notifications fill them; `rust/tests/mail.rs` renders them against PHP's.

use laravel::time::civil::Date;

use super::inline_css;
use super::markdown::{ButtonColor, MarkdownMail, escape};
use crate::enums::BudgetNotificationType;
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
fn founders_signature(lines: &Translations) -> [String; 3] {
    [
        lines.get("Best,"),
        lines.get("Álvaro & Víctor"),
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
        .raw("<div style=\"height: 40px\"></div>")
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
            &lines.get("We support Open Banking connections so your transactions sync automatically. Head to Settings > Connections to get started."),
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
        .line(&lines.get("We also support Open Banking connections so your transactions sync automatically. Head to Settings > Connections to link your bank directly."))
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
