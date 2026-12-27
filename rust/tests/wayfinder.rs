//! `wayfinder:generate` against the files PHP's Wayfinder wrote for the routes of
//! `resources/wayfinder/routes.txt`, hashed in `tests/fixtures/wayfinder-by-php.json` before the PHP
//! app was removed. After changing the list on purpose, rerun `the_files_are_the_ones_php_generates`
//! with `UPDATE_WAYFINDER_FIXTURE=1` (`cargo test --features test-hooks --test console wayfinder::`),
//! which rewrites the hashes.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use app::services::wayfinder::routes::{NOT_IN_THE_TABLE, known_to_the_frontend};
use app::services::wayfinder::typescript;
use laravel::testing::prelude::*;
use serde::Serialize;

const BY_PHP: &str = include_str!("fixtures/wayfinder-by-php.json");
const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/wayfinder-by-php.json");

#[laravel::test]
async fn the_files_are_the_ones_php_generates(app: Application) -> laravel::Result<()> {
    let by_php: BTreeMap<String, String> = serde_json::from_str(BY_PHP)?;
    let ours = typescript::generate(&known_to_the_frontend(app.routes())?, true)
        .into_iter()
        .map(|(path, content)| {
            let content = content
                .split_inclusive('\n')
                .filter(|line| !line.starts_with("* @see "))
                .collect::<String>();
            (
                path,
                format!("{:032x}", twox_hash::XxHash3_128::oneshot(content.as_bytes())),
            )
        })
        .collect::<BTreeMap<_, _>>();

    if std::env::var_os("UPDATE_WAYFINDER_FIXTURE").is_some() {
        let mut json = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
        ours.serialize(&mut serde_json::Serializer::with_formatter(&mut json, formatter))?;
        json.push(b'\n');
        fs::write(FIXTURE, json)?;
        return Ok(());
    }

    let differ = by_php
        .keys()
        .chain(ours.keys())
        .filter(|path| by_php.get(*path) != ours.get(*path))
        .collect::<BTreeSet<_>>();
    assert!(
        differ.is_empty(),
        "These files changed (if routes.txt changed on purpose, rerun with UPDATE_WAYFINDER_FIXTURE=1): {differ:#?}"
    );

    Ok(())
}

#[laravel::test]
async fn only_the_routes_rust_lacks_are_excused(app: Application) -> laravel::Result<()> {
    let without_handler = known_to_the_frontend(app.routes())?
        .into_iter()
        .filter(|route| route.handler.is_none())
        .map(|route| route.uri)
        .collect::<BTreeSet<_>>();

    assert_eq!(
        without_handler,
        NOT_IN_THE_TABLE.map(str::to_owned).into(),
        "drop the ported routes from NOT_IN_THE_TABLE (src/services/wayfinder/routes.rs)"
    );

    Ok(())
}

#[laravel::test]
async fn the_command_writes_the_files_and_drops_those_of_gone_routes(app: Application) -> laravel::Result<()> {
    let directory = std::env::temp_dir().join(format!("wayfinder-{}", laravel::str::uuid()));
    fs::create_dir_all(directory.join("routes/gone"))?;
    fs::write(directory.join("routes/gone/index.ts"), "")?;
    fs::write(directory.join("app.tsx"), "")?;

    app.command(&format!("wayfinder:generate --path={}", directory.display()))
        .await
        .assert_successful();

    assert!(!directory.join("routes/gone").exists());
    assert!(directory.join("app.tsx").exists());
    assert!(directory.join("wayfinder/index.ts").exists());
    let accounts = fs::read_to_string(directory.join("routes/accounts/index.ts"))?;
    assert!(accounts.contains("* @see app::http::handlers::accounts"));
    assert!(!accounts.contains("Form"), "the form variants need --with-form");
    fs::remove_dir_all(directory)?;

    Ok(())
}
