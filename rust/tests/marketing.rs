//! The public marketing pages, `llms.txt` and the sitemap, ported from the PHP app's
//! `tests/Feature/ComparisonPageTest.php`, `IntegrationsPageTest.php` and `SitemapTest.php`.

use app::models::{Bank, User};
use laravel::db::{self, col, values};
use laravel::model::create;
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
        .satisfies("alternates.en", |url: String| {
            url.ends_with("/compare/fintonic-alternative")
        });
    response.assert_header_contains("link", "/comparativa/alternativa-a-fintonic>; rel=\"canonical\"");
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
async fn a_path_no_route_takes_does_not_start_a_session_nor_remember_its_language(app: Application) {
    app.get("/index.fr.md?lang=es")
        .await
        .assert_not_found()
        .assert_header_missing("set-cookie");
    app.get("/no-such-page?lang=es")
        .await
        .assert_not_found()
        .assert_header_missing("set-cookie");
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
async fn the_integrations_page_loads_the_bank_catalogue_and_counts_it_in_the_page_language(app: Application) {
    app.get("/integraciones")
        .await
        .assert_ok()
        .assert_inertia()
        .equals("countries.1.code", "ES")
        .equals("countries.1.name", "España")
        .has_count_in("countries.1.entries", 50..)
        .satisfies("countries.1.entries", |entries: Vec<serde_json::Value>| {
            entries.iter().any(|entry| entry["key"] == json!(false))
        })
        .satisfies("content.banks_intro", |intro: String| {
            regex::Regex::new(r"^\d\.\d{3} entidades y apps de \d+ países")
                .expect("pattern")
                .is_match(&intro)
        });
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
        .assert_see("/llms.txt</loc>")
        .assert_see("/integraciones</loc>")
        .assert_see("hreflang=\"es\" href=\"")
        .assert_see("/comparativa/alternativa-a-fintonic\"/>")
        .assert_see("/documentation/getting-started?lang=es</loc>")
        .assert_dont_see("/documentation/api/reference/spaces?lang=es</loc>")
        .assert_dont_see(".md</loc>");
}

/// Both backends read the entry: PHP's `unserialize()` fails on anything it didn't write.
#[laravel::test]
async fn the_landing_page_keeps_its_banks_serialized_in_the_cache(app: Application) -> laravel::Result<()> {
    let entry = || db::table("cache").filter(col("key").like("%popular-banks"));
    let serialized = r#"a:1:{i:0;a:2:{s:4:"name";s:7:"Bankéa";s:4:"logo";s:6:"/a.png";}}"#;
    create!(Bank::factory() { name: "Bankéa", logo: Some("/a.png".to_owned()) }).await?;

    app.get("/").await.assert_ok();
    assert_eq!(entry().value::<String>("value").await?.as_deref(), Some(serialized));

    entry()
        .update(values! { value: serialized.replace("/a.png", "/b.png") })
        .await?;
    app.get("/")
        .await
        .assert_inertia()
        .equals("popularBanks.0.logo", "/b.png")
        .has_count("popularBanks", 1);

    Ok(())
}

#[laravel::test]
async fn the_old_budgets_settings_lead_to_the_budgets(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.get("/settings/budgets")
        .acting_as(&user)
        .await
        .assert_redirect_to("/budgets");
    app.delete("/settings/budgets")
        .acting_as(&user)
        .await
        .assert_redirect_to("/budgets");
    app.get("/settings/budgets").await.assert_redirect_to("/register");

    Ok(())
}

fn app_with_an_openai_token() -> Application {
    app::testing::configure()
        .with_env("OPENAI_APPS_CHALLENGE", "token-123")
        .create()
}

#[laravel::test(app = app_with_an_openai_token)]
async fn the_chatgpt_directory_reads_the_bare_token(app: Application) {
    let response = app.get("/.well-known/openai-apps-challenge").await;

    response
        .assert_ok()
        .assert_header("content-type", "text/plain; charset=UTF-8");
    assert_eq!(response.text(), "token-123");
}

#[laravel::test]
async fn without_a_token_the_chatgpt_directory_finds_nothing(app: Application) {
    app.get("/.well-known/openai-apps-challenge").await.assert_not_found();
}
