//! `api:docs`: the API reference pages, written from the OpenAPI spec.

use std::fs;
use std::io;
use std::path::Path;

use laravel::console::{Console, command};

use crate::services::documentation::Config;
use crate::services::documentation::api_reference::{ApiReference, GROUPS_DIRECTORY};

/// Write the API reference pages (resources/docs/documentation/60-integrations/20-api) from the OpenAPI spec
// @parity command:api:docs
#[command("api:docs")]
pub async fn api_docs(console: &mut Console) -> laravel::Result<u8> {
    let root = Config::load().await?.root;
    let pages = ApiReference::current()?.pages();

    // A group that no longer exists leaves its page behind otherwise. Best effort, as
    // `File::deleteDirectory()` is: what can't be removed is overwritten below or fails there.
    let _ = fs::remove_dir_all(root.join(GROUPS_DIRECTORY));

    for (path, contents) in &pages {
        let file = root.join(path);
        if let Some(directory) = file.parent() {
            fs::create_dir_all(directory).map_err(|error| failed("create", directory, &error))?;
        }
        fs::write(&file, contents).map_err(|error| failed("write", &file, &error))?;
        console.line(format!("Wrote {path}"));
    }

    console.info(format!("API reference written: {} pages.", pages.len()));

    Ok(0)
}

/// An I/O error that says which file it was about.
fn failed(action: &str, path: &Path, error: &io::Error) -> laravel::Error {
    laravel::Error::msg(format!("Could not {action} {}: {error}", path.display()))
}
