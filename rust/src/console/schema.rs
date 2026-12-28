//! `schema:check`: whether the database has every migration this binary was built with. The image
//! runs it instead of `migrate` where it mustn't change the schema (`docker/rust/README.md`).

use std::collections::HashSet;

use laravel::console::{Console, command};
use laravel::db;

use super::console_output;

/// The dump `migrate` loads into an empty database, which records the PHP migrations it includes.
const DUMP: &str = include_str!("../../database/schema/mysql-schema.sql");

/// Fail when the database lacks a migration of the schema dump, without changing it
#[command("schema:check")]
pub async fn check_schema(console: &mut Console) -> laravel::Result<u8> {
    let ran: HashSet<String> = db::table("migrations")
        .pluck::<String>("migration")
        .await?
        .into_iter()
        .collect();
    let missing: Vec<&str> = dumped_migrations().filter(|name| !ran.contains(*name)).collect();
    if missing.is_empty() {
        console_output::info(console, "The database has every migration.");

        return Ok(0);
    }

    console_output::error(
        console,
        &format!("The database is behind: it lacks {} migration(s).", missing.len()),
    );
    for name in missing {
        console.line(format!("  {name}"));
    }

    Ok(1)
}

/// The names in the dump's `INSERT INTO `migrations`` lines: `… VALUES (1,'<name>',1);`.
fn dumped_migrations() -> impl Iterator<Item = &'static str> {
    DUMP.lines()
        .filter(|line| line.starts_with("INSERT INTO `migrations`"))
        .filter_map(|line| line.split('\'').nth(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_migration_the_dump_records() {
        let names: Vec<&str> = dumped_migrations().collect();

        assert_eq!(names.len(), DUMP.matches("INSERT INTO `migrations`").count());
        assert!(names.len() > 250);
        assert!(names.iter().all(|name| name.starts_with(char::is_numeric)));
    }
}
