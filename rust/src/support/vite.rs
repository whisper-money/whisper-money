//! The order of Laravel PHP's `@vite` tags, over the tags `laravel::view::vite()` renders.
//!
//! PHP's `Vite` preloads every asset it is about to load, the entries themselves included, and
//! puts all the preloads first: the stylesheets' (`rel="preload" as="style"`), then the scripts'
//! (`rel="modulepreload"`), then the stylesheets and the entry scripts. `laravel-rust` renders
//! the stylesheets first and never preloads an entry, so the 1 MB `app` bundle is the last file
//! the browser asks for. The page then mounts later than on PHP, and a screen the onboarding
//! picks from the viewport width once mounted can be picked after the window was resized.

use std::collections::HashSet;

use laravel::context;

const LINK_HEADER: &str = "vite.link_header";

/// PHP's `@vite` tags for `entries`, whose preloads [`take_link_header`] then gives as a header. The
/// dev server's tags are left alone, as PHP preloads nothing while it runs.
#[must_use]
pub fn tags(entries: &[String]) -> String {
    let tags = laravel::view::vite(entries);
    if tags.as_str().contains("/@vite/client") {
        return tags.into_string();
    }

    let each: Vec<String> = entries
        .iter()
        .map(|entry| laravel::view::vite([entry]).into_string())
        .collect();
    let (preloads, loads) = in_preload_order(&each);
    if !preloads.is_empty() {
        context::add_hidden(LINK_HEADER, link_header(&preloads));
    }

    [preloads, loads].concat().join("\n")
}

/// The `Link` header for the page this request rendered, once, or nothing when it rendered none.
#[must_use]
pub fn take_link_header() -> Option<String> {
    let link = context::get_hidden(LINK_HEADER);
    context::forget_hidden(LINK_HEADER);

    link
}

/// The tags that preload and those that load, each once, from what `laravel::view::vite()` renders
/// for each entry. PHP preloads the stylesheets, then every entry followed by what it imports.
#[must_use]
pub fn in_preload_order(tags_of_each_entry: &[String]) -> (Vec<String>, Vec<String>) {
    let mut style_preloads = Vec::new();
    let mut script_preloads = Vec::new();
    let mut stylesheets = Vec::new();
    let mut scripts = Vec::new();
    let mut others = Vec::new();

    for tags in tags_of_each_entry {
        let mut import_preloads = Vec::new();

        for tag in tags.lines() {
            if let Some(rest) = tag.strip_prefix(r#"<link rel="stylesheet" "#) {
                style_preloads.push(format!(r#"<link rel="preload" as="style" {rest}"#));
                stylesheets.push(tag.to_owned());
            } else if let Some(rest) = tag.strip_prefix(r#"<link rel="modulepreload" "#) {
                import_preloads.push(format!(r#"<link rel="modulepreload" as="script" {rest}"#));
            } else if let Some(rest) = tag
                .strip_prefix(r#"<script type="module" src="#)
                .and_then(|rest| rest.strip_suffix("></script>"))
            {
                script_preloads.push(format!(r#"<link rel="modulepreload" as="script" href={rest}>"#));
                scripts.push(tag.to_owned());
            } else {
                others.push(tag.to_owned());
            }
        }

        script_preloads.append(&mut import_preloads);
    }

    (
        unique([style_preloads, script_preloads].concat()),
        unique([stylesheets, scripts, others].concat()),
    )
}

fn unique(tags: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();

    tags.into_iter().filter(|tag| seen.insert(tag.clone())).collect()
}

/// `<url>; rel="…"; as="…"` for each preload tag, with whatever other attributes it carries.
fn link_header(preloads: &[String]) -> String {
    preloads
        .iter()
        .filter_map(|tag| {
            let attributes: Vec<&str> = tag.strip_prefix("<link ")?.strip_suffix('>')?.split(' ').collect();
            let url = attributes
                .iter()
                .find_map(|attribute| attribute.strip_prefix("href="))?;
            let others: Vec<&str> = attributes
                .iter()
                .filter(|attribute| !attribute.starts_with("href="))
                .copied()
                .collect();

            Some(format!("<{}>; {}", url.trim_matches('"'), others.join("; ")))
        })
        .collect::<Vec<_>>()
        .join(", ")
}
