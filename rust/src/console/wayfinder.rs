//! `wayfinder:generate`: the TypeScript the frontend imports its routes from, which Vite runs this
//! for when `WAYFINDER_COMMAND` names it (`rust/README.md`, "Building the frontend without PHP").

use std::path::PathBuf;

use laravel::Application;
use laravel::console::{Console, command};

use crate::console::user_setup::project_root;
use crate::services::wayfinder;

/// Generate TypeScript files for your actions and routes
#[command("wayfinder:generate")]
pub async fn generate(
    /// Where to write them, instead of `resources/js`
    #[arg(long)]
    path: Option<PathBuf>,
    /// Generate the form variants
    #[arg(long)]
    with_form: bool,
    app: &Application,
    console: &mut Console,
) -> laravel::Result<u8> {
    let base = match path {
        Some(path) => path,
        None => {
            let base = project_root().join("resources/js");
            if !base.is_dir() {
                console.error(format!("{} is not a directory: check APP_BASE_PATH.", base.display()));
                return Ok(1);
            }
            base
        }
    };
    let routes = wayfinder::routes::known_to_the_frontend(app.routes())?;

    wayfinder::files::write(&base, &wayfinder::typescript::generate(&routes, with_form))?;
    console.info(format!(
        "[Wayfinder] Generated actions and routes in {}",
        base.display()
    ));

    Ok(0)
}
