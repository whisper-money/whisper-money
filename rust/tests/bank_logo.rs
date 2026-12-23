//! Which bank logo URLs we keep (`BankLogoTest.php`), beyond what `banks:check-logos` replays.

use app::services::banking::bank_logo::{accepted, is_accepted};
use laravel::testing::prelude::*;

#[laravel::test]
async fn only_our_own_logos_and_the_listed_hosts_are_kept(_app: Application) -> laravel::Result<()> {
    for logo in [
        "https://enablebanking.com/brands/ES/Abanca/",
        "https://EnableBanking.com/brands/ES/Abanca/",
        "https://enablebanking.com",
        "https://cdn-logos.gocardless.com/ais/BBVA_BBVAESMM.png",
        "https://whisper.money/storage/banks/logos/bank.png",
        "https://storage.googleapis.com/gc-prd-institution_icons-production/bank_uk",
        "/images/banks/logos/bbva.png",
        "http://localhost/storage/banks/logos/uploaded.png",
    ] {
        assert!(is_accepted(logo).await?, "{logo}");
        assert_eq!(accepted(Some(logo)).await?.as_deref(), Some(logo));
    }

    assert_eq!(accepted(None).await?, None);
    for logo in [
        "",
        "https://example.com/logo.png",
        "https://cdn.enablebanking.com/logo.png",
        "https://notenablebanking.com/logo.png",
        "http://enablebanking.com/brands/ES/Abanca/",
        "https://enablebanking.com:8443/brands/ES/Abanca/",
        "https://user@enablebanking.com/brands/ES/Abanca/",
        "https://storage.googleapis.com/another-bucket/logo.png",
        "https://storage.googleapis.com/gc-prd-institution_icons-production/../another-bucket/logo.png",
        "https://storage.googleapis.com/gc-prd-institution_icons-production/%2e%2e/another-bucket/logo.png",
        "/storage/logo.png",
        "/images/banks/logos/../../favicon.ico",
        "//example.com/logo.png",
        "logo.png",
        "data:image/png;base64,AAAA",
        "http://localhost/storage/other/bank.png",
        "http://localhost/storage/banks/logos/../../secret.png",
    ] {
        assert!(!is_accepted(logo).await?, "{logo}");
        assert_eq!(accepted(Some(logo)).await?, None);
    }

    Ok(())
}

#[cfg(feature = "test-hooks")]
#[laravel::test(app = app::testing::create)]
async fn the_logo_host_list_can_be_configured(_app: Application) -> laravel::Result<()> {
    let hooks = laravel::resolve::<app::test_hooks::TestState>().await?;
    hooks.set_config(serde_json::from_value(
        serde_json::json!({ "banking.logo_hosts": { "logos.example.org": "/brands/" } }),
    )?);

    assert!(is_accepted("https://logos.example.org/brands/bank.png").await?);
    assert!(!is_accepted("https://logos.example.org/other/bank.png").await?);
    assert!(!is_accepted("https://enablebanking.com/brands/ES/Abanca/").await?);

    Ok(())
}
