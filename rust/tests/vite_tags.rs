use app::support::vite::in_preload_order;

#[test]
fn every_entry_is_preloaded_before_what_it_imports_and_each_file_once() {
    let app = [
        r#"<link rel="stylesheet" href="/build/assets/app.css">"#,
        r#"<link rel="modulepreload" href="/build/assets/vendor.js">"#,
        r#"<script type="module" src="/build/assets/app.js"></script>"#,
    ]
    .join("\n");
    let onboarding = [
        r#"<link rel="modulepreload" href="/build/assets/vendor.js">"#,
        r#"<link rel="modulepreload" href="/build/assets/form.js">"#,
        r#"<script type="module" src="/build/assets/onboarding.js"></script>"#,
    ]
    .join("\n");

    let (preloads, loads) = in_preload_order(&[app, onboarding]);

    assert_eq!(
        preloads,
        [
            r#"<link rel="preload" as="style" href="/build/assets/app.css">"#,
            r#"<link rel="modulepreload" as="script" href="/build/assets/app.js">"#,
            r#"<link rel="modulepreload" as="script" href="/build/assets/vendor.js">"#,
            r#"<link rel="modulepreload" as="script" href="/build/assets/onboarding.js">"#,
            r#"<link rel="modulepreload" as="script" href="/build/assets/form.js">"#,
        ],
    );
    assert_eq!(
        loads,
        [
            r#"<link rel="stylesheet" href="/build/assets/app.css">"#,
            r#"<script type="module" src="/build/assets/app.js"></script>"#,
            r#"<script type="module" src="/build/assets/onboarding.js"></script>"#,
        ],
    );
}

#[test]
fn the_preloads_keep_the_integrity_and_nonce() {
    let rendered = r#"<script type="module" src="/build/assets/app.js" integrity="sha384-x" nonce="n"></script>"#;

    assert_eq!(
        in_preload_order(&[rendered.to_owned()]),
        (
            vec![
                r#"<link rel="modulepreload" as="script" href="/build/assets/app.js" integrity="sha384-x" nonce="n">"#
                    .to_owned()
            ],
            vec![rendered.to_owned()],
        ),
    );
}

#[test]
fn a_missing_manifest_is_said_once() {
    let missing = "<!-- Vite manifest not found -->".to_owned();

    assert_eq!(
        in_preload_order(&[missing.clone(), missing.clone()]),
        (vec![], vec![missing])
    );
}
