//! `wayfinder:generate` against PHP's: `scripts/wayfinder-routes.php` lists the routes the frontend
//! knows and hashes the files PHP makes of them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use app::services::wayfinder::routes::{NOT_IN_THE_TABLE, known_to_the_frontend};
use app::services::wayfinder::typescript;
use laravel::testing::prelude::*;
use serde_json::Value;

const BY_PHP: &str = include_str!("fixtures/wayfinder-by-php.json");
const INVENTORY: &str = include_str!("../../parity/inventory.json");
const REGENERATE: &str = "run `php rust/scripts/wayfinder-routes.php`";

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

    let differ = by_php
        .keys()
        .chain(ours.keys())
        .filter(|path| by_php.get(*path) != ours.get(*path))
        .collect::<BTreeSet<_>>();
    assert!(
        differ.is_empty(),
        "PHP writes these otherwise (if its routes changed, {REGENERATE}): {differ:#?}"
    );

    Ok(())
}

/// CI keeps the inventory equal to PHP's own routes, so this catches a route PHP gained or renamed.
#[laravel::test]
async fn the_list_has_every_route_of_the_php_app(app: Application) -> laravel::Result<()> {
    let inventory: Value = serde_json::from_str(INVENTORY)?;
    let by_php = inventory["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["kind"] == "route")
        .map(|item| {
            let route = &item["signature"];
            let methods = route["methods"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str);
            [
                methods.collect::<Vec<_>>().join("|"),
                route["uri"].as_str().unwrap_or_default().to_owned(),
                route["name"].as_str().unwrap_or("-").to_owned(),
                route["action"].as_str().unwrap_or_default().to_owned(),
            ]
            .join(" ")
        })
        .collect::<BTreeSet<_>>();
    let listed = known_to_the_frontend(app.routes())?
        .into_iter()
        .map(|route| {
            let methods = route.methods.iter().filter(|method| *method != "head");
            let controller = route.controller.unwrap_or_else(|| "Closure".to_owned());
            [
                methods
                    .map(|method| method.to_uppercase())
                    .collect::<Vec<_>>()
                    .join("|"),
                route.uri,
                route.name.unwrap_or_else(|| "-".to_owned()),
                route
                    .action
                    .map_or_else(|| controller.clone(), |action| format!("{controller}@{action}")),
            ]
            .join(" ")
        })
        .collect::<BTreeSet<_>>();

    let differ = by_php.symmetric_difference(&listed).collect::<Vec<_>>();
    assert!(
        differ.is_empty(),
        "resources/wayfinder/routes.txt isn't PHP's routes: {REGENERATE}. {differ:#?}"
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
