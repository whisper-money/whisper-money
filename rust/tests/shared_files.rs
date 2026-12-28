//! Checks of the files both apps share, which PHP's suite reads straight from the repository: the
//! translations, the installed app's manifest, the documentation's pictures, the marketing copy and
//! the frontend sources they have to agree with.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use app::currencies::CURRENCIES;
use app::locale::{TranslationFile, Translations, language_lines};
use app::services::documentation;
use app::services::marketing::{content, integrations_page};
use laravel::testing::prelude::*;
use regex::Regex;
use serde_json::Value;

use crate::support::repository_file;

fn repository(path: &str) -> PathBuf {
    laravel::config().app.base_path.join(path)
}

/// Every file under `directory`, however deep, with one of the `extensions`.
fn files_under(directory: &Path, extensions: &[&str]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(directory).expect("a directory") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(files_under(&path, extensions));
        } else if path
            .extension()
            .is_some_and(|extension| extensions.iter().any(|wanted| extension == *wanted))
        {
            found.push(path);
        }
    }

    found
}

fn captures(pattern: &str, text: &str) -> Vec<String> {
    Regex::new(pattern)
        .expect("a pattern")
        .captures_iter(text)
        .map(|found| found[1].to_owned())
        .collect()
}

/// `autotests` is off: a file no suite declares compiles nowhere and never runs.
#[laravel::test]
async fn every_test_file_belongs_to_a_suite(_app: Application) {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let suites: String = files_under(&tests.join("suites"), &["rs"])
        .iter()
        .map(|suite| std::fs::read_to_string(suite).expect("a suite"))
        .collect();

    let mut orphans = Vec::new();
    for path in files_under(&tests, &["rs"]) {
        let name = path.strip_prefix(&tests).expect("a test file");
        // A nested file is a module of its folder's: `mail/updates.rs` of `mail.rs` or `mail/mod.rs`.
        let folder = path.parent().expect("a folder");
        let declaration = format!("mod {};", name.file_stem().unwrap_or_default().to_string_lossy());
        let declared = name.starts_with("suites")
            || suites.contains(&format!("\"../{}\"", name.display()))
            || [folder.join("mod.rs"), folder.with_extension("rs")]
                .iter()
                .any(|parent| std::fs::read_to_string(parent).is_ok_and(|code| code.contains(&declaration)));
        if !declared {
            orphans.push(name.to_owned());
        }
    }

    assert!(
        orphans.is_empty(),
        "declare {orphans:?} in one of rust/tests/suites/*.rs, or in their folder's module"
    );
}

// LocalizationTest.php and LocalizedCopyTest.php

/// Spanish is the reference: English copy without a translation must not reach production.
#[laravel::test]
async fn every_english_language_line_is_translated_to_spanish(_app: Application) {
    let files = files_under(&repository("lang/en"), &["php"]);
    assert!(!files.is_empty());

    for path in files {
        let file = path.file_stem().and_then(|name| name.to_str()).expect("a name");
        let (english, spanish) = (language_lines("en", file), language_lines("es", file));
        let missing: Vec<_> = english.keys().filter(|key| !spanish.contains_key(*key)).collect();

        assert!(!english.is_empty(), "lang/en/{file}.php has no lines");
        assert!(missing.is_empty(), "lang/es/{file}.php lacks {missing:#?}");
    }
}

/// The literal keys the frontend passes to `__()`, and the currency names the backend translates.
#[laravel::test]
async fn every_translatable_key_is_translated_to_spanish(_app: Application) {
    let mut keys = BTreeSet::new();
    for path in files_under(&repository("resources/js"), &["ts", "tsx"]) {
        let code = std::fs::read_to_string(&path).expect("a source file");
        keys.extend(captures(r"__\(\s*'([^'\\]*(?:\\.[^'\\]*)*)'\s*[,)]", &code));
        keys.extend(captures(r#"__\(\s*"([^"\\]*(?:\\.[^"\\]*)*)"\s*[,)]"#, &code));
    }
    assert!(!keys.is_empty());
    keys.extend(CURRENCIES.iter().map(|currency| currency.name.to_owned()));

    let spanish = TranslationFile::of("es").lines();
    let missing: Vec<_> = keys.iter().filter(|key| !spanish.contains_key(*key)).collect();

    assert!(missing.is_empty(), "lang/es.json lacks {missing:#?}");
}

#[laravel::test]
async fn an_account_balance_is_saldo_and_an_amount_importe_in_spanish(_app: Application) {
    let spanish = Translations::of("es");
    for (key, line) in [
        ("Balance", "Saldo"),
        ("Current Balance", "Saldo Actual"),
        ("Save Balance", "Guardar Saldo"),
        ("Amount", "Importe"),
    ] {
        assert_eq!(spanish.get(key), line);
    }

    // `:balance` is a placeholder, not copy.
    let balance = Regex::new(r"(?i)(?:^|[^:\w])balances?\b").expect("a pattern");
    let lines = TranslationFile::of("es").lines();
    let untranslated: Vec<_> = lines
        .values()
        .filter_map(Value::as_str)
        .filter(|line| balance.is_match(line))
        .collect();
    assert!(untranslated.is_empty(), "{untranslated:#?}");
}

// PwaTest.php

/// The manifest as the app serves it.
async fn manifest(app: &Application) -> Value {
    let response = app.get("/favicon/site.webmanifest").await;
    response.assert_ok();

    response.json()
}

#[laravel::test]
async fn the_service_worker_is_served(app: Application) {
    app.get("/sw.js")
        .await
        .assert_ok()
        .assert_header_contains("content-type", "javascript");
}

/// Standalone, not fullscreen: an installed Android app then paints its status bar from the page's
/// theme colour instead of leaving a black band at the top.
#[laravel::test]
async fn the_manifest_starts_at_the_dashboard_in_standalone(app: Application) {
    let manifest = manifest(&app).await;

    assert_eq!(manifest["start_url"], "/dashboard");
    assert_eq!(manifest["display"], "standalone");
}

#[laravel::test]
async fn the_landing_page_detects_an_installed_app_in_the_display_mode_the_manifest_asks_for(app: Application) {
    let display = manifest(&app).await["display"].as_str().expect("a mode").to_owned();

    assert!(repository_file("resources/js/pages/welcome.tsx").contains("isInstalledPwa()"));
    assert!(repository_file("resources/js/lib/pwa.ts").contains(&format!("(display-mode: {display})")));
}

/// An installed app keeps the mode it was installed with until Chrome updates it.
#[laravel::test]
async fn the_landing_page_still_detects_the_installs_made_under_the_fullscreen_manifest(_app: Application) {
    assert!(repository_file("resources/js/lib/pwa.ts").contains("(display-mode: fullscreen)"));
}

/// Chrome would paint the navigation bar in that one colour, whatever the theme.
#[laravel::test]
async fn the_manifest_has_no_theme_colour(app: Application) {
    let manifest = manifest(&app).await;

    assert!(manifest.is_object());
    assert_eq!(manifest.get("theme_color"), None);
}

#[laravel::test]
async fn the_manifest_paints_the_splash_with_the_light_background(app: Application) {
    assert_eq!(manifest(&app).await["background_color"], "#ffffff");
}

/// The root view, the manifest and use-appearance.tsx carry these two as #ffffff and #1c1c1c: when
/// this fails, derive every copy again.
#[laravel::test]
async fn the_background_tokens_the_hard_coded_copies_come_from_have_not_drifted(_app: Application) {
    let css = repository_file("resources/css/app.css");

    assert!(css.contains("--background: oklch(1 0 0);"));
    assert!(css.contains("--background: oklch(0.225 0 0);"));
}

// AuthenticatedLayoutSafeAreaTest.php and PopoverSafeAreaTest.php

#[laravel::test]
async fn the_signed_in_layout_applies_the_safe_area_on_the_scrolling_shell(_app: Application) {
    assert!(
        repository_file("resources/js/layouts/app/app-sidebar-layout.tsx")
            .contains(r#"className="pt-safe min-w-0 overflow-x-clip pb-[90px] md:pb-0""#)
    );
    assert!(!repository_file("resources/js/components/app-sidebar-header.tsx").contains("pt-safe"));
}

#[laravel::test]
async fn a_popover_keeps_clear_of_the_top_safe_area(_app: Application) {
    assert!(
        repository_file("resources/js/components/ui/popover.tsx").contains(
            "collisionPadding={collisionPadding ?? { top: safeAreaTopPadding, right: 8, bottom: 8, left: 8 }}"
        )
    );
    assert!(repository_file("resources/css/app.css").contains("--safe-area-top: env(safe-area-inset-top, 0px);"));
}

// DocumentationImagesTest.php and DocumentationTest.php

/// The files the documentation embeds with `![...](...)`: its recordings, or its screenshots.
async fn documentation_embeds(recordings: bool) -> laravel::Result<BTreeSet<String>> {
    let root = documentation::Config::load().await?.root;
    let embeds: BTreeSet<String> = files_under(&root, &["md"])
        .iter()
        .flat_map(|page| {
            let markdown = std::fs::read_to_string(page).expect("a page");
            captures(r"!\[[^\]]*\]\(([^)\s]+)\)", &markdown)
        })
        .filter(|url| (url.ends_with(".mp4") || url.ends_with(".webm")) == recordings)
        .collect();
    assert!(!embeds.is_empty());

    Ok(embeds)
}

/// Both `url` and its companion file are served, from the documentation's own folder.
async fn assert_served_with(app: &Application, url: &str, companion: &str) {
    assert!(
        url.starts_with("/docs/documentation/"),
        "{url} is not under /docs/documentation/"
    );
    for file in [url, companion] {
        assert_eq!(app.get(file).await.status(), 200, "{file}, for {url}");
    }
}

#[laravel::test]
async fn every_documentation_screenshot_has_a_light_and_a_dark_copy(app: Application) -> laravel::Result<()> {
    for light in documentation_embeds(false).await? {
        let (name, extension) = light.rsplit_once('.').expect("an extension");

        assert_served_with(&app, &light, &format!("{name}-dark.{extension}")).await;
    }

    Ok(())
}

/// Without a poster the page shows a black rectangle until the recording is played.
#[laravel::test]
async fn every_documentation_recording_has_its_poster(app: Application) -> laravel::Result<()> {
    for recording in documentation_embeds(true).await? {
        let (name, _) = recording.rsplit_once('.').expect("an extension");

        assert_served_with(&app, &recording, &format!("{name}-poster.jpg")).await;
    }

    Ok(())
}

#[laravel::test]
async fn every_mermaid_block_of_the_documentation_names_a_diagram_that_is_drawn(_app: Application) {
    let mut drawn = 0;
    for page in files_under(&repository("resources/docs/documentation"), &["md"]) {
        let markdown = std::fs::read_to_string(&page).expect("a page");
        let blocks = markdown.matches("```mermaid").count();
        if blocks == 0 {
            continue;
        }

        let diagrams = captures(r"(?m)^\s*%% diagram: ([a-z0-9-]+)$", &markdown);
        assert_eq!(
            diagrams.len(),
            blocks,
            "{} has a block without a diagram",
            page.display()
        );
        for diagram in &diagrams {
            assert!(
                repository(&format!("resources/docs/diagrams/{diagram}.svg")).is_file(),
                "{diagram}"
            );
        }
        drawn += diagrams.len();
    }

    assert!(drawn > 0);
}

// IntegrationsPageTest.php

#[laravel::test]
async fn the_integrations_copy_names_the_connect_flows_providers_with_the_same_logos(_app: Application) {
    let registry = repository_file("resources/js/lib/connect-providers.tsx");
    let provider =
        Regex::new(r"institution: \{\s*name: '([^']+)',\s*country: '[^']+',\s*logo: '([^']+)'").expect("a pattern");
    let offered: BTreeSet<(String, Option<String>)> = provider
        .captures_iter(&registry)
        .map(|found| (found[1].to_owned(), Some(found[2].to_owned())))
        .collect();
    let named: BTreeSet<(String, Option<String>)> = content()
        .api_providers
        .iter()
        .map(|(name, app)| (name.clone(), app.logo.clone()))
        .collect();

    assert!(!offered.is_empty());
    assert_eq!(named, offered);
}

#[laravel::test]
async fn the_integrations_page_offers_the_countries_the_connect_flow_offers(_app: Application) {
    let flow = repository_file("resources/js/hooks/use-connect-flow.ts");
    let codes = captures(r"(?s)CONNECT_COUNTRY_CODES = \[(.*?)\] as const;", &flow);
    let mut offered = captures(r"(?m)^\s*'([A-Z]{2})',$", &codes[0]);
    let mut named: Vec<String> = content().countries.keys().cloned().collect();
    offered.sort();
    named.sort();

    assert!(!offered.is_empty());
    assert_eq!(named, offered);
}

#[laravel::test]
async fn the_committed_bank_catalogue_is_a_real_one_without_repeated_banks(_app: Application) -> laravel::Result<()> {
    let catalogue: Value = serde_json::from_str(&repository_file(integrations_page::CATALOGUE))?;
    let countries = catalogue["countries"].as_object().expect("the countries");

    assert!(
        catalogue["source"]
            .as_str()
            .is_some_and(|source| source.contains("/aspsps"))
    );
    assert!(!countries.is_empty());
    for (code, banks) in countries {
        assert!(content().countries.contains_key(code), "{code}");
        let banks = banks.as_array().expect("the banks");
        let names: BTreeSet<&str> = banks.iter().filter_map(|bank| bank["name"].as_str()).collect();
        assert_eq!(names.len(), banks.len(), "{code} lists a bank twice");
        assert!(!names.contains(integrations_page::TEST_INSTITUTION), "{code}");
    }

    Ok(())
}
