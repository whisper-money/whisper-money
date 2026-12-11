use app::support::vite::with_php_preloads;

#[test]
fn the_entries_are_preloaded_first_as_in_php() {
    let rendered = [
        r#"<link rel="stylesheet" href="/build/assets/app.css">"#,
        r#"<link rel="modulepreload" href="/build/assets/vendor.js">"#,
        r#"<script type="module" src="/build/assets/app.js"></script>"#,
        r#"<script type="module" src="/build/assets/onboarding.js"></script>"#,
    ]
    .join("\n");

    assert_eq!(
        with_php_preloads(&rendered),
        [
            r#"<link rel="preload" as="style" href="/build/assets/app.css">"#,
            r#"<link rel="modulepreload" as="script" href="/build/assets/app.js">"#,
            r#"<link rel="modulepreload" as="script" href="/build/assets/onboarding.js">"#,
            r#"<link rel="modulepreload" as="script" href="/build/assets/vendor.js">"#,
            r#"<link rel="stylesheet" href="/build/assets/app.css">"#,
            r#"<script type="module" src="/build/assets/app.js"></script>"#,
            r#"<script type="module" src="/build/assets/onboarding.js"></script>"#,
        ]
        .join("\n"),
    );
}

#[test]
fn the_preloads_keep_the_integrity_and_nonce() {
    let rendered = r#"<script type="module" src="/build/assets/app.js" integrity="sha384-x" nonce="n"></script>"#;

    assert_eq!(
        with_php_preloads(rendered),
        [
            r#"<link rel="modulepreload" as="script" href="/build/assets/app.js" integrity="sha384-x" nonce="n">"#,
            rendered,
        ]
        .join("\n"),
    );
}

#[test]
fn the_dev_server_and_a_missing_manifest_are_left_alone() {
    let hot = [
        r#"<script type="module" src="http://localhost:5173/@vite/client"></script>"#,
        r#"<script type="module" src="http://localhost:5173/resources/js/app.tsx"></script>"#,
    ]
    .join("\n");

    assert_eq!(with_php_preloads(&hot), hot);
    assert_eq!(
        with_php_preloads("<!-- Vite manifest not found -->"),
        "<!-- Vite manifest not found -->"
    );
}
