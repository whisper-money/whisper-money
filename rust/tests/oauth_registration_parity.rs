//! Registering an app (`POST /oauth/register`): the answer to the random requests of
//! `fixtures/oauth-register.json` and the client each leaves.

use std::sync::LazyLock;

use app::support::url_parts::UrlParts;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::support::provider_replay;

const FIXTURE: &str = include_str!("fixtures/oauth-register.json");

static RECORDED: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(FIXTURE).expect("the fixture"));

fn list(key: &str) -> &'static Vec<Value> {
    RECORDED[key].as_array().expect(key)
}

#[test]
fn a_uri_is_read_as_parse_url_reads_it() {
    let mismatches: Vec<String> = list("urls")
        .iter()
        .filter_map(|case| {
            let url = case[0].as_str().expect("a URL");
            let rust = UrlParts::parse(url).map_or(Value::Null, |parts| {
                // The recording shows a control character as `_`. No host on the allowlist has
                // either.
                let shown = |part: Option<&str>| part.map(|part| part.replace(char::is_control, "_"));
                json!([
                    shown(parts.scheme),
                    shown(parts.user),
                    shown(parts.pass),
                    shown(parts.host),
                    parts.port
                ])
            });
            (rust != case[1]).then(|| format!("{url:?}: actual {rust} recorded {}", case[1]))
        })
        .collect();

    assert!(list("urls").len() >= 4000);
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[laravel::test(app = app::testing::create)]
async fn an_app_is_registered_or_refused_as_recorded(app: Application) -> laravel::Result<()> {
    let mut mismatches = Vec::new();
    let mut registered = 0;

    for (index, scenario) in list("registrations").iter().enumerate() {
        let text = |key: &str| scenario[key].as_str().expect(key);
        let answer = app
            .post(text("url"))
            .header("content-type", text("type"))
            .body(text("body").to_owned())
            .await;
        let mut body: Value = serde_json::from_str(&answer.text()).unwrap_or_default();
        if let Some(id) = body.get("client_id").and_then(Value::as_str) {
            registered += 1;
            body["client_id"] = json!(id.len());
        }
        let clients = provider_replay::rows(
            "SELECT CAST(JSON_ARRAYAGG(JSON_OBJECT('owner_type', owner_type, 'owner_id', owner_id, 'name', name, \
             'secret', secret, 'provider', provider, 'redirect_uris', redirect_uris, 'grant_types', grant_types, \
             'revoked', revoked, 'dated', IF(created_at IS NOT NULL AND created_at = updated_at, \
             CAST('true' AS JSON), CAST('false' AS JSON)))) AS CHAR) FROM oauth_clients HAVING COUNT(*) > 0"
                .to_owned(),
        )
        .await
        .unwrap_or_default();
        db::table("oauth_clients").delete().await?;

        for (what, rust, recorded) in [
            ("status", json!(answer.status().as_u16()), &scenario["status"]),
            ("answer", body, &scenario["json"]),
            ("clients", json!(clients), &scenario["clients"]),
        ] {
            if rust != *recorded {
                mismatches.push(format!(
                    "#{index} {} {}: {what}: actual {rust} recorded {recorded}",
                    text("url"),
                    text("body")
                ));
            }
        }
    }

    assert!(registered > 200, "only {registered} apps were registered");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}
