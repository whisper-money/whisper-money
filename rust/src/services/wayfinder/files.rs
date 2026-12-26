//! The generated files on disk.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use laravel::prelude::*;

/// The directories that hold nothing but generated files.
const DIRECTORIES: [&str; 3] = ["actions", "routes", "wayfinder"];

/// Writes the files that changed, so Vite reloads no more than it must, and deletes those left from
/// routes that are gone.
pub fn write(base: &Path, files: &BTreeMap<String, String>) -> laravel::Result<()> {
    for (name, content) in files {
        let path = base.join(name);
        if fs::read(&path).is_ok_and(|current| current == content.as_bytes()) {
            continue;
        }
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&path, content))
            .with_context(|| format!("could not write {}", path.display()))?;
    }

    for directory in DIRECTORIES {
        let directory = base.join(directory);
        prune(&directory, &|path| {
            path.strip_prefix(base)
                .is_ok_and(|name| files.contains_key(&*name.to_string_lossy()))
        })
        .with_context(|| format!("could not clean {}", directory.display()))?;
    }

    Ok(())
}

/// Deletes the files `keep` refuses, and the directories left empty.
fn prune(directory: &Path, keep: &impl Fn(&Path) -> bool) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            prune(&entry.path(), keep)?;
        } else if !keep(&entry.path()) {
            fs::remove_file(entry.path())?;
        }
    }

    if fs::read_dir(directory)?.next().is_none() {
        fs::remove_dir(directory)?;
    }

    Ok(())
}
