//! The update emails against PHP's: every view of `resources/views/mail/updates` in every
//! language, as a campaign and as a notice, as `fixtures/update-mails-by-php.php` rendered them.

use app::locale::Translations;
use app::mail::updates::{self, Reader, Standing};
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

use super::app_like_the_fixtures;

#[laravel::test(app = app_like_the_fixtures)]
async fn update_mails_render_as_php_renders_them(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-06-01T12:00:00Z".parse::<Timestamp>()?);
    let fixture: Value = serde_json::from_str(include_str!("../fixtures/update-mails-by-php.json"))?;
    let name = fixture["user_name"].as_str().expect("a name");
    let unsubscribe_url = fixture["unsubscribe_url"].as_str();
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), (updates::VIEWS.len() + 2) * 3 * 2);

    for case in cases {
        let (view, locale) = (
            case["view"].as_str().expect("a view"),
            case["locale"].as_str().expect("a locale"),
        );
        let lines = Translations::of(locale);
        let standing = match case["state"].as_str() {
            Some("grace") => Standing::GracePeriod,
            Some("billed") => Standing::Billed,
            _ => Standing::Free,
        };
        let reader = Reader {
            lines: &lines,
            locale,
            name,
            standing,
        };
        let body = updates::body(view, &reader).expect("a ported view");
        let marketing = case["marketing"].as_bool() == Some(true);
        let mail = updates::with_footer(body, unsubscribe_url.filter(|_| marketing), &lines);

        // The generator's libxml (2.14 and later) writes a no-break space as is; the one CI and
        // production run, and so the Rust inliner, as `&nbsp;` (see `drip_replay.rs`).
        let php_html = case["html"].as_str().expect("html").replace('\u{a0}', "&nbsp;");
        assert_eq!(mail.html(&lines), php_html, "the HTML of {view} in {locale}");
        assert_eq!(
            mail.text(&lines),
            case["text"].as_str().expect("text"),
            "the text of {view} in {locale}"
        );
        assert_eq!(
            lines.get("40% off Whisper Money until 1 December"),
            case["subject"].as_str().expect("a subject")
        );
    }

    Ok(())
}
