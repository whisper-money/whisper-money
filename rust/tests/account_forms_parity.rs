//! The settings forms that create and edit an account: the payloads `fixtures/account-forms.json`
//! sent as random users, sent again over the same rows. Each answer, every error of every field
//! included, and the accounts it leaves with their details and balances must be the same.

use app::models::User;
use laravel::cache;
use laravel::http::client as http;
use laravel::queue;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::ledger_forms_parity::{lines, text};
use crate::support::{first_difference, replay, whole_floats_as_integers};

/// Every account of the user's with its detail and balances, but for the ids each side makes up.
/// The recording keeps a bank id in the case it was sent in, which every comparison ignores.
async fn state(user: Uuid) -> laravel::Result<Value> {
    Ok(json!({
        "currency": User::find_or_fail(user).await?.currency_code,
        "accounts": lines(
            "name, lower(coalesce(bank_id, '-')), currency_code, type, ownership_percentage, ownership_applies_to_balance, coalesce(space_id, '-'), created_at, updated_at, \
             coalesce((select concat_ws('~', property_type, coalesce(address, '-'), coalesce(purchase_price, '-'), coalesce(purchase_date, '-'), coalesce(area_value, '-'), coalesce(area_unit, '-'), coalesce(notes, '-'), coalesce(revaluation_percentage, '-'), coalesce((select name from accounts as loans where loans.id = linked_loan_account_id), '-'), updated_at) from real_estate_details where account_id = accounts.id), '-'), \
             coalesce((select concat_ws('~', annual_interest_rate, loan_term_months, start_date, original_amount, updated_at) from loan_details where account_id = accounts.id), '-'), \
             coalesce((select concat_ws('~', coalesce(credit_limit, '-'), coalesce(statement_closing_date, '-'), updated_at) from credit_card_details where account_id = accounts.id), '-'), \
             coalesce((select concat_ws('~', count(*), min(balance_date), max(balance_date), sum(balance), coalesce(sum(invested_amount), '-')) from account_balances where account_id = accounts.id), '-')",
            &format!("accounts where user_id = '{user}'"),
        ).await?,
    }))
}

/// Without the ids each side makes up, and the owner the recording happens to have loaded, which no
/// client reads.
fn settled(mut answer: Value) -> Value {
    whole_floats_as_integers(&mut answer);
    if let Some(account) = answer.as_object_mut().filter(|answer| answer.contains_key("id")) {
        account.remove("id");
        account.remove("user");
        if let Some(card) = account.get_mut("credit_card_detail").and_then(Value::as_object_mut) {
            card.remove("id");
        }
    }

    answer
}

/// The recording has the model as it was just built, without the columns the database filled in,
/// where the app sends them all: only what was recorded is compared.
fn only_sent_by(recorded: &Value, rust: Value) -> Value {
    match (recorded, rust) {
        (Value::Object(recorded), Value::Object(rust)) => rust
            .into_iter()
            .filter_map(|(key, value)| Some((key.clone(), only_sent_by(recorded.get(&key)?, value))))
            .collect(),
        (_, rust) => rust,
    }
}

#[laravel::test]
async fn the_account_forms_take_and_refuse_what_was_recorded(app: Application) -> laravel::Result<()> {
    let _rates = http::fake().with("*", http::response().status(404));
    let _queue = queue::fake();
    let worlds: Vec<Value> = serde_json::from_str(include_str!("fixtures/account-forms.json"))?;
    let mut mismatches = Vec::new();
    let mut compared = 0;

    for (index, world) in worlds.iter().enumerate() {
        replay(&world["sql"]).await?;
        let user_id = text(world, "user").parse::<Uuid>()?;

        for (number, step) in world["steps"].as_array().expect("steps").iter().enumerate() {
            app.travel_to(text(step, "at").parse::<Timestamp>()?);
            cache::flush().await?;
            let user = User::find_or_fail(user_id).await?;
            let request = match text(step, "method") {
                "PATCH" => app.patch(text(step, "uri")),
                _ => app.post(text(step, "uri")),
            };
            let response = request
                .body(text(step, "body").to_owned())
                .acting_as(&user)
                .header("content-type", "application/json")
                .header("accept", "application/json")
                .await;
            let status = response.status().as_u16();
            compared += 1;

            let mut rust = json!({ "status": status, "answer": null, "state": null });
            if status == 302 {
                rust["answer"] = response
                    .session("errors")
                    .map(|bags| bags["default"].clone())
                    .unwrap_or_default();
            } else if status == 201 {
                rust["answer"] = settled(only_sent_by(&step["answer"], response.json()));
            } else if status < 500 && status != 404 {
                rust["answer"] = settled(response.json());
            }
            if !step["state"].is_null() {
                rust["state"] = state(user_id).await?;
            }
            let recorded =
                json!({ "status": step["status"], "answer": settled(step["answer"].clone()), "state": step["state"] });
            if let Some(difference) = first_difference("", &rust, &recorded) {
                mismatches.push(format!(
                    "#{index}.{number} {} {} {}: {}",
                    text(step, "method"),
                    text(step, "uri"),
                    text(step, "body").chars().take(500).collect::<String>(),
                    difference.chars().take(900).collect::<String>()
                ));
            }
        }
    }

    assert_eq!(compared, 800);
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(60).cloned().collect::<Vec<_>>().join("\n")
    );

    Ok(())
}
