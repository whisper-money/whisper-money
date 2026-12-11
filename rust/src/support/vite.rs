//! The order of Laravel PHP's `@vite` tags, over the tags `laravel::view::vite()` renders.
//!
//! PHP's `Vite` preloads every asset it is about to load, the entries themselves included, and
//! puts all the preloads first: the stylesheets' (`rel="preload" as="style"`), then the scripts'
//! (`rel="modulepreload"`), then the stylesheets and the entry scripts. `laravel-rust` renders
//! the stylesheets first and never preloads an entry, so the 1 MB `app` bundle is the last file
//! the browser asks for. The page then mounts later than on PHP, and a screen the onboarding
//! picks from the viewport width once mounted can be picked after the window was resized.

/// Reorders the tags `laravel::view::vite()` rendered into PHP's order, adding the preloads of
/// the stylesheets and entry scripts. The dev server's tags are left alone, as PHP preloads
/// nothing while it runs, and so is anything that isn't one of the three kinds of tag.
pub fn with_php_preloads(tags: &str) -> String {
    if tags.contains("/@vite/client") {
        return tags.to_owned();
    }

    let mut style_preloads = Vec::new();
    let mut entry_preloads = Vec::new();
    let mut import_preloads = Vec::new();
    let mut stylesheets = Vec::new();
    let mut scripts = Vec::new();
    let mut others = Vec::new();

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
            entry_preloads.push(format!(r#"<link rel="modulepreload" as="script" href={rest}>"#));
            scripts.push(tag.to_owned());
        } else {
            others.push(tag.to_owned());
        }
    }

    [
        style_preloads,
        entry_preloads,
        import_preloads,
        stylesheets,
        scripts,
        others,
    ]
    .concat()
    .join("\n")
}
