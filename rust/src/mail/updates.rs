//! The update emails (`App\Mail\UpdateEmail`): one-off campaigns and notices written as Blade views
//! under `resources/views/mail/updates`, which `email:update` sends by the view's name. Each view
//! is ported here as a function, block by block, under the name of its file.

use laravel::mail::{Mailable, Message};
use serde::Serialize;

use super::MarketingUnsubscribe;
use super::markdown::{ButtonColor, MarkdownMail, escape};
use crate::config::mail::DripFrom;
use crate::locale::Translations;
use crate::models::User;
use crate::parity::PortOf;

/// Every view `email:update` can send, by the name of its Blade file.
pub const VIEWS: [&str; 11] = [
    "black-friday-2026",
    "black-friday-last-day-2026",
    "first-update-jan-2026",
    "mcp-launch-aug-2026",
    "price-increase-cancelling-oct-2026",
    "price-increase-extension-oct-2026",
    "price-increase-last-days-cancelling-oct-2026",
    "price-increase-last-days-oct-2026",
    "price-increase-last-days-subscribers-oct-2026",
    "price-increase-oct-2026",
    "price-increase-subscribers-oct-2026",
];

/// Where the reader's `default` subscription stands, which one view tells apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Standing {
    /// No subscription Stripe can still collect on.
    #[default]
    Free,
    /// Cancelled, but still running until `ends_at` (`onGracePeriod()`).
    GracePeriod,
    /// A subscription Stripe still collects on (`collectableSubscription()`).
    Billed,
}

/// What a view reads: the reader's language and name, and where their subscription stands.
pub struct Reader<'a> {
    pub lines: &'a Translations,
    pub locale: &'a str,
    pub name: &'a str,
    pub standing: Standing,
}

/// The body of `view`, or none when there is no such view.
#[must_use]
pub fn body(view: &str, reader: &Reader<'_>) -> Option<MarkdownMail> {
    let lines = reader.lines;
    let mail = match view {
        "black-friday-2026" => black_friday(reader),
        "black-friday-last-day-2026" => black_friday_last_day(reader),
        "first-update-jan-2026" => first_update(reader.name),
        "mcp-launch-aug-2026" => mcp_launch(reader),
        "price-increase-cancelling-oct-2026" => price_increase_cancelling(lines, reader.name),
        "price-increase-extension-oct-2026" => price_increase_extension(reader),
        "price-increase-last-days-cancelling-oct-2026" => price_increase_last_days_cancelling(lines, reader.name),
        "price-increase-last-days-oct-2026" => price_increase_last_days(lines, reader.name),
        "price-increase-last-days-subscribers-oct-2026" => price_increase_last_days_subscribers(lines, reader.name),
        "price-increase-oct-2026" => price_increase(lines, reader.name),
        "price-increase-subscribers-oct-2026" => price_increase_subscribers(lines, reader.name),
        _ => return None,
    };

    Some(mail)
}

/// One of the views above, to one reader (`App\Mail\UpdateEmail`): a campaign, which carries the
/// unsubscribe link and headers, or a notice, which doesn't. The subject doubles as a translation
/// key, so it reads in the reader's language when the line exists, and as given when it doesn't.
// @parity mailable:App\Mail\UpdateEmail
#[derive(Clone, Debug, Serialize)]
pub struct UpdateEmail {
    pub user: User,
    #[serde(rename = "viewName")]
    pub view_name: String,
    #[serde(rename = "emailSubject")]
    pub email_subject: String,
    pub marketing: bool,
    #[serde(skip)]
    standing: Standing,
    #[serde(skip)]
    unsubscribe: Option<MarketingUnsubscribe>,
}

impl UpdateEmail {
    /// # Errors
    ///
    /// Fails when the reader's subscription can't be read, or a campaign's unsubscribe link can't
    /// be signed (no `APP_KEY`).
    pub async fn new(user: User, view_name: String, email_subject: String, marketing: bool) -> laravel::Result<Self> {
        let subscription = user.default_subscription().await?;
        let standing = if subscription
            .as_ref()
            .is_some_and(|subscription| subscription.on_grace_period())
        {
            Standing::GracePeriod
        } else if user.collectable_subscription().await?.is_some() {
            Standing::Billed
        } else {
            Standing::Free
        };
        let unsubscribe = marketing
            .then(|| MarketingUnsubscribe::for_user(user.id, None))
            .transpose()?;

        Ok(Self {
            user,
            view_name,
            email_subject,
            marketing,
            standing,
            unsubscribe,
        })
    }
}

impl Mailable for UpdateEmail {
    fn build(&self) -> laravel::Result<Message> {
        let locale = self.user.preferred_locale();
        let lines = Translations::of(locale);
        let reader = Reader {
            lines: &lines,
            locale,
            name: &self.user.name,
            standing: self.standing,
        };
        let body = body(&self.view_name, &reader)
            .ok_or_else(|| laravel::Error::msg(format!("View [mail.updates.{}] not found.", self.view_name)))?;
        // Replies go to the founders' inbox: update emails invite people to write back.
        let mut message = Message::new()
            .subject(lines.get(&self.email_subject))
            .reply_to(vec![DripFrom::address()]);
        if let Some(unsubscribe) = &self.unsubscribe {
            message = unsubscribe.headers(message);
        }

        Ok(
            with_footer(body, self.unsubscribe.as_ref().map(MarketingUnsubscribe::url), &lines)
                .into_message(message, &lines),
        )
    }
}

impl PortOf for UpdateEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\UpdateEmail";
}

/// The `mail.partials.marketing-unsubscribe` subcopy: the link on a campaign; on a notice the slot
/// is there but empty, as the partial's `@isset` leaves it.
#[must_use]
pub fn with_footer(body: MarkdownMail, unsubscribe_url: Option<&str>, lines: &Translations) -> MarkdownMail {
    let Some(url) = unsubscribe_url else {
        return body.subcopy_slot("", "");
    };
    let label = lines.get("Stop receiving news and offers");

    body.subcopy_slot(&format!("<a href=\"{}\">{}</a>", escape(url), escape(&label)), &label)
}

/// `route($name)`: the app's URL and the route's path.
fn route(path: &str) -> String {
    format!("{}{path}", laravel::config().app.url)
}

/// A line of markdown the view wraps a translated line in, such as `**{{ __('…') }}**`: `template`
/// with `{}` standing for the line, escaped in the HTML part and as it is in the text part.
fn wrapped(mail: MarkdownMail, template: &str, line: &str) -> MarkdownMail {
    mail.paragraph(&template.replace("{}", &escape(line)), &template.replace("{}", line))
}

fn bold(mail: MarkdownMail, line: &str) -> MarkdownMail {
    wrapped(mail, "**{}**", line)
}

/// Lines of a view written as its Blade source: each `⟦key⟧` is `{{ __('key') }}`, translated and
/// escaped in the HTML part, as it is in the text part; the rest is kept byte for byte, as the
/// tables' padding is.
fn source(lines: &Translations, rows: &[&str]) -> (Vec<String>, Vec<String>) {
    let fill = |row: &str, escaped: bool| {
        let mut out = String::new();
        let mut rest = row;
        while let Some((before, after)) = rest.split_once('⟦') {
            let (key, after) = after.split_once('⟧').unwrap_or((after, ""));
            let line = lines.get(key);
            out.push_str(before);
            out.push_str(&if escaped { escape(&line) } else { line });
            rest = after;
        }
        out.push_str(rest);
        out
    };

    (
        rows.iter().map(|row| fill(row, true)).collect(),
        rows.iter().map(|row| fill(row, false)).collect(),
    )
}

fn table(mail: MarkdownMail, lines: &Translations, rows: &[&str]) -> MarkdownMail {
    let (markdown, text) = source(lines, rows);
    mail.table(&markdown, &text)
}

/// The table every price-increase email shows.
fn price_table(mail: MarkdownMail, lines: &Translations) -> MarkdownMail {
    table(
        mail,
        lines,
        &[
            "| ⟦Plan⟧        | ⟦Today⟧  | ⟦From 1 October⟧ |",
            "| :---------------------- | :----------------- | :------------------------- |",
            "| **⟦Monthly⟧** | ⟦€3.99⟧  | **⟦€8.99⟧**      |",
            "| **⟦Yearly⟧**  | ⟦€23.88⟧ | **⟦€53.94⟧**     |",
        ],
    )
}

/// The opening every translated view shares: its title and `Hi :name,`.
fn opening(lines: &Translations, title: &str, name: &str) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.get(title))
        .line(&lines.line_with("Hi :name,", &[("name", name)]))
}

/// Víctor's signature, under the title `title`.
fn victor(mail: MarkdownMail, lines: &Translations, title: &str) -> MarkdownMail {
    mail.lines(&["Víctor Falcón Ruíz".to_owned(), lines.get(title)])
}

fn founders(mail: MarkdownMail, lines: &Translations) -> MarkdownMail {
    mail.lines(&[lines.get("Álvaro & Víctor"), lines.get("Founders of Whisper Money")])
}

fn lines_of(mut mail: MarkdownMail, lines: &Translations, keys: &[&str]) -> MarkdownMail {
    for key in keys {
        mail = mail.line(&lines.get(key));
    }
    mail
}

/// `mail.partials.black-friday-2026-offer`: the prices before and after the code, and the code.
fn black_friday_offer(mail: MarkdownMail, lines: &Translations) -> MarkdownMail {
    let mail = table(
        mail,
        lines,
        &[
            "| ⟦Plan⟧        | ⟦Usual price⟧  | ⟦Your first year⟧                          |",
            "| :---------------------- | :----------------------- | :--------------------------------------------------- |",
            "| **⟦Yearly⟧**  | ⟦€53.94 a year⟧ | **⟦€32.36 a year⟧** (⟦€2.70 a month⟧) |",
            "| **⟦Monthly⟧** | ⟦€8.99 a month⟧ | **⟦€5.39 a month for 12 months⟧**          |",
        ],
    );
    let panel = [
        lines.line_with("Your code: :code", &[("code", "**BLACKFRIDAY40**")]),
        lines.get("On the payment page, tap \"Add promotion code\" and type it in."),
        lines.get(
            "The code is for a first paid subscription: if you have paid for Whisper Money before, it will not apply.",
        ),
    ];
    let markdown: Vec<String> = panel.iter().map(|line| escape(line)).collect();

    mail.panel(&markdown.join("\n\n"), &panel.join("\n\n")).line(&lines.get(
        "After the first year it renews at the usual price, €53.94 a year or €8.99 a month. You can cancel whenever you like before then.",
    ))
}

fn black_friday(reader: &Reader<'_>) -> MarkdownMail {
    let lines = reader.lines;
    let mail = opening(lines, "40% off your first year", reader.name).line(&lines.get(
        "From today until Tuesday 1 December at 23:59 (Madrid time), Whisper Money is 40% off for your whole first year.",
    ));
    let mail = black_friday_offer(mail, lines)
        .line(&lines.get("We would go for the yearly plan. It is the cheapest way in: €2.70 a month for bank connections that bring your movements in on their own, AI that categorises them for you, and rules, budgets and reports with no limits."))
        .button(&lines.get("Get 40% off"), &route("/subscribe"), ButtonColor::Primary);
    let mail = lines_of(
        mail,
        lines,
        &[
            "We build Whisper Money just the two of us, with no investors and no ads. Your subscription is what pays for it, and your data stays yours.",
            "Questions before then? Hit reply. We read every one.",
        ],
    );

    founders(mail, lines)
}

fn black_friday_last_day(reader: &Reader<'_>) -> MarkdownMail {
    let lines = reader.lines;
    let mail = opening(lines, "Last day for 40% off", reader.name).line(&lines.get("The Black Friday discount ends tonight at 23:59 (Madrid time). This is the last email we will send you about it: after tonight the code stops working and the price goes back to normal."));
    let mail = black_friday_offer(mail, lines)
        .button(&lines.get("Use my 40% off"), &route("/subscribe"), ButtonColor::Primary)
        .line(&lines.get("And if the free plan is what works for you, stay on it. It is not going anywhere, and we are glad to have you here either way."));

    founders(mail, lines)
}

/// The one view written in English only, straight in markdown.
fn first_update(name: &str) -> MarkdownMail {
    let raw = |mail: MarkdownMail, markdown: &str| mail.paragraph(markdown, markdown);
    let panel = "**Join our Discord community** – Share ideas, report bugs, or just chat about privacy-first finance. [Join our comminity](https://discord.gg/m8hUhx6D9D).\n\n**Check our Roadmap** – See what's coming next and vote on features you care about:\n[whispermoney.userjot.com/roadmap](https://whispermoney.userjot.com/roadmap)\n\n**Request Features** – Have an idea? I want to hear it:\n[whispermoney.userjot.com](https://whispermoney.userjot.com/)";

    let mail = raw(
        MarkdownMail::new(),
        "# A Personal Thank You & What's Next for Whisper Money",
    )
    .paragraph(&format!("Hi {},", escape(name)), &format!("Hi {name},"));
    let mail = [
        "It's Víctor here, the solo developer behind Whisper Money. I'm writing from my personal email because I wanted to reach out and share some exciting news with you.",
        "## We're Growing! 🎉",
        "Since launching, Whisper Money has already reached [**+240 stars on GitHub**](https://github.com/whisper-money/whisper-money) – which is honestly massive for a privacy-first finance app!",
        "Even more meaningful: we now have our first paying users. This means I need to keep improving the product to earn your trust every day.",
        "## I Need Your Help",
        "Whisper Money is a small project built by one person (me!), but it can become something amazing with your input. Here's how you can help shape the future:",
    ]
    .iter()
    .fold(mail, |mail, markdown| raw(mail, markdown))
    .panel(panel, panel);
    let mail = [
        "## Why This Matters",
        "Building a privacy-first alternative to mainstream finance apps is a big challenge. Every star on GitHub, every feature request, every Discord message helps me understand what you need. And because this is a solo project, your feedback directly shapes what gets built next.",
        "**Feel free to reply to this email** – I read every message personally.",
        "Thank you for trusting Whisper Money with your financial data. Your privacy is my priority, always.",
    ]
    .iter()
    .fold(mail, |mail, markdown| raw(mail, markdown));

    mail.button(
        "Join the Discord Comminity",
        "https://discord.gg/m8hUhx6D9D",
        ButtonColor::Primary,
    )
    .paragraph(
        "Víctor Falcón Ruíz</br></br>\nFounder & Solo Developer, Whisper Money",
        "Víctor Falcón Ruíz\nFounder & Solo Developer, Whisper Money",
    )
}

fn mcp_launch(reader: &Reader<'_>) -> MarkdownMail {
    let lines = reader.lines;
    let mail = lines_of(
        opening(lines, "I just wanted to know one number", reader.name),
        lines,
        &[
            "A few Sundays ago I sat down to work out what I had spent eating out in July. One number. That was the whole plan.",
            "I opened Whisper Money, went into the transactions, filtered by category, fixed the dates and added it all up. By the time I had the number I had forgotten why I wanted it.",
        ],
    );
    let mail = bold(
        mail,
        &lines.get("The data was never the problem. Getting an answer out of it was."),
    );
    let mail = lines_of(
        mail,
        lines,
        &[
            "Álvaro and I had been going round on that one for a while.",
            "So I went and built it.",
            "You can now connect Whisper Money to ChatGPT and just ask:",
            "\"How much did I spend on restaurants this month?\"",
            "\"How am I doing on my budgets?\"",
            "\"Where is my money going?\"",
            "\"Has my net worth grown this year?\"",
            "It answers with your real numbers, the ones from your own accounts.",
        ],
    );
    let mail = bold(mail, &lines.get("And it works the other way round as well."));
    let mail = lines_of(
        mail,
        lines,
        &[
            "Say \"note down 40 euros on groceries\" and the transaction is waiting for you in the app. Same for setting up a new budget.",
            "It works with Claude too, if that is the assistant you use.",
        ],
    );
    let privacy = lines.get("One thing we want to be precise about, because this is a privacy first app. Nothing gets connected until you connect it yourself, from your settings, under AI Connector. While it is connected, the assistant reads your data in order to answer you, and those conversations live in your own account with that assistant, under their rules and not ours. When you want out, you remove Whisper Money from the connected apps inside ChatGPT and it stops answering. If you never connect it, nothing changes for you.");
    let mut mail = mail
        .panel(&escape(&privacy), &privacy)
        .line(&lines.get("Connecting it is a handful of clicks, and it is a lot easier to watch than to read. So I recorded myself doing the whole thing, from connecting it to asking the first question."));
    // The video is in Spanish, so its heads-up only goes to the other languages.
    if reader.locale != "es" {
        mail = mail.line(
            &lines.get("The video is in Spanish. YouTube auto-generated subtitles do a decent job if you need them."),
        );
    }
    let mail = lines_of(
        mail.button(
            &lines.get("Watch how it works"),
            "https://youtu.be/QSSd6z5UZ_M",
            ButtonColor::Primary,
        ),
        lines,
        &[
            "It comes with Pro, by the way.",
            "If you try it, hit reply and tell us what you asked it first. We read every email.",
        ],
    );

    victor(mail, lines, "Co-founder and solo developer, Whisper Money")
}

fn price_increase_cancelling(lines: &Translations, name: &str) -> MarkdownMail {
    let mail = lines_of(
        opening(lines, "Before your subscription ends", name),
        lines,
        &[
            "You cancelled your Whisper Money subscription. It stays active until the end of the current period, and then it stops. That is your call, and I am not here to argue with it.",
            "I am here because something changes on 1 October that I will not be able to undo for you later.",
            "On 1 October the price goes up.",
        ],
    );
    let mail = bold(
        price_table(mail, lines),
        &lines.get("That is 125% more. More than double."),
    );
    let mail = mail.line(&lines.get("Your subscription is on the old price. While it is alive, it stays there. Reactivate it before it ends and you carry on at €3.99, or €23.88 a year, for as long as you keep it."));
    let mail = bold(mail, &lines.get("The day it ends, that price ends with it."));
    let mail = lines_of(
        mail,
        lines,
        &[
            "Coming back later means the new price: €8.99 a month, or €53.94 a year. It applies to everyone who subscribes after 30 September at 23:59 CEST.",
            "Why it is going up: our banking provider is expensive, and we want more of them so the app works outside Europe. AI does more of your work every month and it costs us money. And this has to pay for itself to last. We are two people, Álvaro and me, not a company with deep pockets.",
        ],
    )
    .button(&lines.get("Reactivate my subscription"), &route("/settings/billing"), ButtonColor::Primary);
    let mail = lines_of(
        mail,
        lines,
        &[
            "The button opens Manage Plan. From there, Manage Subscription takes you to Stripe. Two clicks and it is back.",
            "Thank you for having paid for this. That, and the people on the free plan, is what has kept it going.",
            "And if something here is what made you cancel, hit reply and tell me. That is worth more to me than the cancellation.",
        ],
    );

    victor(mail, lines, "Co-founder and solo developer, Whisper Money")
}

fn price_increase_extension(reader: &Reader<'_>) -> MarkdownMail {
    let lines = reader.lines;
    let mail = lines_of(
        opening(lines, "One more day at the old price", reader.name),
        lines,
        &[
            "Yesterday and today, Whisper Money showed the wrong price.",
            "It said €8.99 a month, while the old €3.99 was still valid until tonight.",
            "That was a bug, and it was mine. I am sorry.",
        ],
    );
    let mail = bold(mail, &lines.get("To make up for it, the old price gets one more day: it now lasts until tomorrow, Thursday 1 October, at 23:59 CEST."));
    let mail = match reader.standing {
        Standing::GracePeriod => mail
            .line(&lines.get("You cancelled, but your subscription is still running on the old price, so your deadline is not tomorrow: reactivate it any time before it ends and you keep that price for as long as you keep the subscription."))
            .button(&lines.get("Reactivate my subscription"), &route("/settings/billing"), ButtonColor::Primary),
        Standing::Billed => {
            let first = lines.get("None of this changes what you pay.");
            let second = lines.get("Your subscription keeps the price you signed up at for as long as you keep it, so there is nothing for you to do.");
            mail.paragraph(
                &format!("**{}** {}", escape(&first), escape(&second)),
                &format!("**{first}** {second}"),
            )
        }
        Standing::Free => mail
            .line(&lines.get("Subscribe before then and you keep €3.99 a month, or €23.88 a year, for as long as you keep your subscription."))
            .button(&lines.get("Subscribe at €3.99"), &route("/subscribe"), ButtonColor::Primary),
    };
    let mail = mail.line(&lines.get("If the bug caused you any trouble, reply to this email and I will sort it out."));

    victor(mail, lines, "Co-founder and solo developer, Whisper Money")
}

fn price_increase_last_days_cancelling(lines: &Translations, name: &str) -> MarkdownMail {
    let mail = opening(lines, "Reactivate it and you keep €3.99", name).line(&lines.get(
        "You cancelled your subscription, but it keeps running until the end of your current period, and it is still on the old price.",
    ));
    let mail = lines_of(
        price_table(mail, lines),
        lines,
        &[
            "That price is tied to the subscription itself. While it is alive you can reactivate it and carry on at €3.99 a month, or €23.88 a year, for as long as you keep it. The day it ends, that price is gone for good, and I will not be able to give it back to you.",
            "What changes on 1 October is that there stops being a cheaper subscription to come back to. Starting again after that would mean €8.99 a month, or €53.94 a year.",
            "This is the last email I will send you about it. If you want to keep that price, reactivate before your subscription ends.",
        ],
    )
    .button(&lines.get("Reactivate my subscription"), &route("/settings/billing"), ButtonColor::Primary);
    let mail = lines_of(
        mail,
        lines,
        &[
            "The button takes you to Manage Plan, and from there Manage Subscription opens Stripe. It is a couple of clicks.",
            "And if something made you cancel, reply to this email and tell me. If I can fix it, I would much rather do that than lose you.",
        ],
    );

    victor(mail, lines, "Co-founder and solo developer, Whisper Money")
}

fn price_increase_last_days(lines: &Translations, name: &str) -> MarkdownMail {
    let mail = opening(lines, "Five days left at the old price", name).line(&lines.get("On 1 October Whisper Money goes from €3.99 to €8.99 a month. This is the last email I will send you about it, and your last chance to subscribe at the price you see today: you have until Wednesday 30 September."));
    let mail = lines_of(
        price_table(mail, lines),
        lines,
        &[
            "Your price lives inside your subscription, not on the pricing page. Subscribe now and yours stays at €3.99 a month, or €23.88 a year, for as long as you keep it. The increase only applies to subscriptions created afterwards.",
            "It is going up because bank connections and AI are what make Whisper Money worth opening, and both cost us more every month. There are two of us, Álvaro and me, and we would like to keep doing this for a long time.",
        ],
    )
    .button(&lines.get("Keep the €3.99 price"), &route("/subscribe"), ButtonColor::Primary);
    let mail = lines_of(
        mail,
        lines,
        &[
            "After 30 September at 23:59 CEST the old price is gone, and I will not be able to bring it back for you.",
            "And if the free plan is what works for you, stay on it. It is not going anywhere, and I am glad to have you here either way.",
        ],
    );

    victor(mail, lines, "Co-founder and solo developer, Whisper Money")
}

fn price_increase_last_days_subscribers(lines: &Translations, name: &str) -> MarkdownMail {
    let mail = opening(lines, "Keep your subscription, keep your price", name).line(&lines.get("On 1 October Whisper Money goes to €8.99 a month, or €53.94 a year. From that day on, nobody who subscribes can get the price you pay now."));
    let mail = bold(
        mail,
        &lines.get("Your subscription keeps the price you signed up at, for as long as you keep it."),
    );
    let mail = lines_of(
        mail,
        lines,
        &[
            "But if you cancel and your subscription ends, that price is gone for good. Coming back later would mean paying the new one, and I will not be able to give you the old one back.",
            "So if you ever think about cancelling, reply to this email first. If something is not working for you, I would rather fix it.",
            "Thank you for supporting us. Subscriptions like yours are what keep Whisper Money going.",
        ],
    );

    victor(mail, lines, "Co-founder and solo developer, Whisper Money")
}

fn price_increase(lines: &Translations, name: &str) -> MarkdownMail {
    let mail = opening(lines, "I am raising the price on 1 October", name).line(&lines.get("On 1 October the price of Whisper Money goes up. I would rather tell you myself than have you find it on the pricing page."));
    let mail = bold(
        price_table(mail, lines),
        &lines.get("That is 125% more. More than double."),
    );
    let mail = lines_of(
        mail,
        lines,
        &[
            "Subscribe before 30 September at 23:59 CEST and you keep the price you see today. Not for a year. For as long as you keep the subscription.",
            "Your price lives inside your own subscription. Raising it only changes what new ones cost. Yours does not move.",
            "On the yearly plan that is €30.06, every year you stay.",
            "There are three reasons.",
            "Bank connections are what make this app worth opening, and our provider charges us for every one of them. We want more providers, so it works outside Europe too.",
            "AI does more of your work every month. Categories, rules, answers about your own numbers. All of it costs us money.",
            "And this has to pay for itself to last. We are putting in more hours than I can count, and €3.99 does not cover them.",
            "We are two people. Álvaro and me, on this every day. No company with deep pockets behind us, and no wish to become one.",
        ],
    )
    .button(&lines.get("Subscribe before 1 October"), &route("/subscribe"), ButtonColor::Primary);
    let mail = lines_of(
        mail,
        lines,
        &[
            "From 1 October the page says €8.99. There is no going back to €3.99.",
            "Thank you for being here, whether you pay for a plan or use the free one. Both keep this going.",
            "Questions before then? Hit reply. I read every one.",
        ],
    );

    victor(mail, lines, "Co-founder and solo developer, Whisper Money")
}

fn price_increase_subscribers(lines: &Translations, name: &str) -> MarkdownMail {
    let mail = opening(lines, "Your price is not going up", name)
        .line(&lines.get("On 1 October the price of Whisper Money goes up, for new subscriptions."));
    let mail = bold(
        price_table(mail, lines),
        &lines.get("Yours is not one of them. You keep paying what you pay now."),
    );
    let mail = lines_of(
        mail,
        lines,
        &[
            "Your price lives inside your own subscription. Raising it only changes what new ones cost. For as long as you keep yours, it does not move.",
            "There is one way to lose it: cancel. If your subscription ends and you come back later, you come back at the new price.",
            "Why it is going up: our banking provider is expensive, and we want more of them so the app works outside Europe. AI does more of your work every month and it costs us money. And this has to pay for itself to last. We are two people, Álvaro and me, not a company with deep pockets.",
            "There is nothing for you to do. I just did not want you seeing the new price on the site and wondering what it meant for you.",
            "Thank you for paying for this. That, and the people on the free plan, is what keeps it going.",
        ],
    );

    victor(mail, lines, "Co-founder and solo developer, Whisper Money")
}
