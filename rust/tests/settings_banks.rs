//! `App\Http\Controllers\Settings\BankController`, ported from `tests/Feature/Settings/BankTest.php`.

use app::models::{Bank, User};
use laravel::http::client::Attachment;
use laravel::model::create;
use laravel::storage;
use laravel::testing::prelude::*;

#[laravel::test]
async fn the_search_puts_exact_then_prefix_matches_first(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let stranger = User::factory().create().await?;
    for name in ["Online Banking Demo", "ING Wholesale Banking", "ING", "My Savings Bank"] {
        create!(Bank { name: name }).await?;
    }
    create!(Bank {
        name: "ING Personal Vault",
        user_id: user.id
    })
    .await?;
    create!(Bank {
        name: "ING Hidden",
        user_id: stranger.id
    })
    .await?;

    let response = app.get("/settings/banks?search=ING").acting_as(&user).await;

    let names: Vec<_> = response.json()["data"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|bank| bank["name"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "ING",
            "ING Personal Vault",
            "ING Wholesale Banking",
            "My Savings Bank",
            "Online Banking Demo"
        ]
    );
    let keys: Vec<_> = response.json()["data"][0]
        .as_object()
        .expect("a bank")
        .keys()
        .cloned()
        .collect();
    assert_eq!(keys, ["id", "user_id", "name", "logo"]);

    Ok(())
}

#[laravel::test]
async fn a_user_adds_a_bank_of_their_own_with_a_square_logo(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("public")?;
    let user = User::factory().create().await?;

    let response = app
        .post("/settings/banks")
        .acting_as(&user)
        .header("accept", "application/json")
        .attach("logo", Attachment::fake_image("logo.png", 100, 100))
        .form([("name", "Bank With Logo")])
        .await;
    response.assert_ok().assert_json_path("name", "Bank With Logo");

    let bank = Bank::first_where(Bank::name.eq("Bank With Logo"))
        .await?
        .expect("the bank");
    assert_eq!(bank.user_id, Some(user.id));
    let logo = bank.logo.expect("a logo");
    let path = logo.split("/storage/").nth(1).expect("a public URL");
    assert!(path.starts_with("banks/logos/"));
    disk.assert_exists(path).await;

    Ok(())
}

#[laravel::test]
async fn a_logo_has_to_be_a_small_square_image(app: Application) -> laravel::Result<()> {
    storage::fake("public")?;
    let user = User::factory().create().await?;

    for logo in [
        Attachment::fake("document.pdf", 100),
        Attachment::fake_image("logo.png", 200, 100),
        Attachment::fake_image("logo.png", 600, 600),
    ] {
        app.post("/settings/banks")
            .acting_as(&user)
            .header("accept", "application/json")
            .attach("logo", logo)
            .form([("name", "Test Bank")])
            .await
            .assert_unprocessable()
            .assert_invalid(&["logo"]);
    }

    app.post("/settings/banks")
        .header("accept", "application/json")
        .form([("name", "Test Bank")])
        .await
        .assert_unauthorized();

    Ok(())
}
