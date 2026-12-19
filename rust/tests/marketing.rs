//! The public marketing pages, `llms.txt` and the sitemap, ported from the PHP app's
//! `tests/Feature/ComparisonPageTest.php`, `IntegrationsPageTest.php` and `SitemapTest.php`.

use laravel::testing::prelude::*;

#[laravel::test]
async fn a_comparison_page_is_published_in_each_language_at_its_own_address(app: Application) {
    let response = app.get("/comparativa/alternativa-a-fintonic").await;

    response
        .assert_ok()
        .assert_inertia()
        .component("comparison")
        .equals("page.key", "fintonic")
        .equals("page.rival", "Fintonic")
        .equals("pageLocale", "es")
        .equals("labels.head_to_head", "Cara a cara")
        .equals("alternates.en", "http://localhost:8000/compare/fintonic-alternative");
    response.assert_header_contains(
        "link",
        "<http://localhost:8000/comparativa/alternativa-a-fintonic>; rel=\"canonical\"",
    );
    response.assert_header_contains("link", "rel=\"alternate\"; hreflang=\"x-default\"");
}

#[laravel::test]
async fn a_comparison_page_has_a_markdown_twin(app: Application) {
    app.get("/compare/fintonic-alternative.md")
        .await
        .assert_ok()
        .assert_header("content-type", "text/markdown; charset=UTF-8")
        .assert_header_contains("link", "/compare/fintonic-alternative>; rel=\"canonical\"")
        .assert_see("| Dimension | Fintonic | Whisper Money |")
        .assert_see("## What people already using it say");
}

#[laravel::test]
async fn a_slug_of_another_language_or_of_no_page_is_not_found(app: Application) {
    app.get("/compare/alternativa-a-fintonic").await.assert_not_found();
    app.get("/comparativa/fintonic-alternative.md").await.assert_not_found();
    app.get("/compare/nothing").await.assert_not_found();
    app.get("/compare/fintonic-alternative/extra").await.assert_not_found();
}

#[laravel::test]
async fn the_integrations_page_lists_what_can_be_connected_with_its_count(app: Application) {
    let response = app.get("/integraciones").await;

    response
        .assert_ok()
        .assert_inertia()
        .component("integrations")
        .equals("pageLocale", "es")
        .equals("countries.0.code", "WW")
        .equals("countries.0.name", "En todo el mundo")
        .equals("countries.0.entries.0.key", true)
        .equals(
            "labels",
            json!({
                "cta": "Crear mi cuenta gratis",
                "pricing": "Ver todos los precios",
                "back": "Volver al inicio",
                "other_language": "View this page in English",
            }),
        );
    response.assert_header_contains("link", "/integraciones.md>; rel=\"alternate\"; type=\"text/markdown\"");
}

#[laravel::test]
async fn the_integrations_page_has_a_markdown_twin(app: Application) {
    app.get("/integrations.md")
        .await
        .assert_ok()
        .assert_header_contains("link", "/integrations>; rel=\"canonical\"")
        .assert_see("### Worldwide (WW)")
        .assert_see("Coinbase (key)")
        .assert_dont_see(":count");
}

#[laravel::test]
async fn the_product_summary_links_the_comparisons_in_its_language(app: Application) {
    app.get("/index.es.md")
        .await
        .assert_ok()
        .assert_header_contains("link", "/?lang=es>; rel=\"canonical\"")
        .assert_see("## Comparativas")
        .assert_see("/comparativa/alternativa-a-fintonic)");
}

#[laravel::test]
async fn llms_txt_lists_the_pages_the_docs_and_the_api(app: Application) {
    app.get("/llms.txt")
        .await
        .assert_ok()
        .assert_header("content-type", "text/plain; charset=UTF-8")
        .assert_see("## Comparisons (English)")
        .assert_see("/compare/fintonic-alternative.md)")
        .assert_see("/api/v1/openapi.json): the whole REST API")
        .assert_see("## Documentation (English)")
        .assert_see("/documentation/getting-started.md?lang=es)")
        .assert_see("## Notes");
}

#[laravel::test]
async fn the_sitemap_lists_every_public_page_with_its_languages(app: Application) {
    app.get("/sitemap.xml")
        .await
        .assert_ok()
        .assert_header("content-type", "application/xml")
        .assert_see("<loc>http://localhost:8000/llms.txt</loc>")
        .assert_see("<loc>http://localhost:8000/integraciones</loc>")
        .assert_see("hreflang=\"es\" href=\"http://localhost:8000/comparativa/alternativa-a-fintonic\"/>")
        .assert_see("<loc>http://localhost:8000/documentation/getting-started?lang=es</loc>")
        .assert_dont_see("<loc>http://localhost:8000/documentation/api/reference/spaces?lang=es</loc>")
        .assert_dont_see(".md</loc>");
}
