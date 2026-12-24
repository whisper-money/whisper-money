//! `App\Services\Widgets\Gateway\ManifestValidator`, the cases of
//! `tests/Feature/Widgets/Gateway/ManifestValidatorTest.php` the random manifests of
//! `widget_manifests_parity.rs` don't reach by name.

use app::services::widgets::endpoints::{ParameterKind, find};
use app::services::widgets::manifest;
use serde_json::{Value, json};

/// The validation errors of `manifest`, by field: empty when it is valid.
fn errors_of(manifest: &Value) -> Vec<(String, Vec<String>)> {
    manifest::validate(manifest).err().unwrap_or_default()
}

fn assert_errors(manifest: &Value, expected: &[(&str, &str)]) {
    let expected: Vec<(String, Vec<String>)> = expected
        .iter()
        .map(|(field, message)| ((*field).to_owned(), vec![(*message).to_owned()]))
        .collect();

    assert_eq!(errors_of(manifest), expected, "{manifest}");
}

/// A valid manifest with `data` as its calls.
fn manifest_with(data: Value) -> Value {
    json!({ "name": "Groceries by month", "size": { "width": "1/2", "height": "m" }, "data": data })
}

#[test]
fn the_plans_example_manifest_is_accepted_as_it_is() {
    let mut manifest = manifest_with(json!({
        "spending": { "endpoint": "GET /analytics/spending-by-category", "params": { "from": "{{range.from}}", "to": "{{range.to}}" } },
        "groceries": { "endpoint": "GET /transactions", "params": { "category_id": "9b1f5c0e-0000-4000-8000-000000000000", "from": "{{range.from}}" }, "paginate": "all" },
        "balances": { "endpoint": "GET /accounts/{account}/balances", "params": { "account": "9b1f5c0e-0000-4000-8000-000000000001", "limit": 10 } },
        "byMonth": { "endpoint": "GET /analytics/aggregate", "params": { "from": "2026-01-01", "to": "{{range.to}}", "group_by": "month,category", "include_subcategories": false } },
    }));
    manifest["size"] =
        json!({ "width": "1/2", "height": "m", "allowed_widths": ["1/2", "1/1"], "allowed_heights": ["m"] });

    assert_eq!(manifest::validate(&manifest), Ok(manifest));
}

#[test]
fn any_frame_but_card_or_none_is_refused() {
    for frame in [json!("borderless"), json!("Card"), json!(false), json!(["none"])] {
        let mut manifest = manifest_with(json!({ "accounts": { "endpoint": "GET /accounts" } }));
        manifest["frame"] = frame;

        assert_errors(
            &manifest,
            &[("frame", "The frame must be \"card\" (the default) or \"none\".")],
        );
    }
}

#[test]
fn any_method_but_get_is_refused() {
    for (method, path) in [
        ("POST", "/transactions"),
        ("DELETE", "/transactions/{transaction}"),
        ("PATCH", "/transactions/{transaction}"),
        ("PUT", "/transactions/{transaction}/labels"),
    ] {
        assert_errors(
            &manifest_with(json!({ "call": {
                "endpoint": format!("{method} {path}"),
                "params": { "transaction": "9b1f5c0e-0000-4000-8000-000000000000" },
            } })),
            &[(
                "data.call.endpoint",
                &format!("Widgets only read data: {method} is not allowed, only GET endpoints are."),
            )],
        );
    }
}

#[test]
fn each_parameter_is_checked_against_its_type() {
    assert_errors(
        &manifest_with(json!({ "call": { "endpoint": "GET /transactions", "params": {
            "from": ["2026-10-01"],
            "label_ids": [["nested"]],
            "min_amount": 100,
        } } })),
        &[
            (
                "data.call.params.from",
                "The from parameter must be a string, a number or a boolean.",
            ),
            (
                "data.call.params.label_ids",
                "The label_ids parameter must be a list of strings or numbers, or a single string.",
            ),
        ],
    );
}

#[test]
fn only_the_dashboard_variables_it_knows_are_accepted() {
    assert_errors(
        &manifest_with(json!({ "call": { "endpoint": "GET /analytics/aggregate", "params": {
            "from": "{{range.start}}",
            "to": "{{range.to}}",
            "label_ids": ["{{user.id}}"],
        } } })),
        &[
            (
                "data.call.params.from",
                "{{range.start}} is not a dashboard variable. The variables are: {{range.from}}, {{range.to}}.",
            ),
            (
                "data.call.params.label_ids",
                "{{user.id}} is not a dashboard variable. The variables are: {{range.from}}, {{range.to}}.",
            ),
        ],
    );
}

#[test]
fn only_a_list_endpoint_is_read_whole_and_without_cursor_parameters() {
    let cashflow = json!({ "endpoint": "GET /analytics/cashflow", "params": { "from": "{{range.from}}", "to": "{{range.to}}" }, "paginate": "all" });
    let rows = json!({ "endpoint": "GET /transactions", "params": { "limit": 50 }, "paginate": "all" });

    assert_errors(
        &manifest_with(json!({
            "cashflow": cashflow,
            "rows": rows,
            "pages": { "endpoint": "GET /transactions", "paginate": "some" },
        })),
        &[(
            "data.pages.paginate",
            "The only paginate value is \"all\", which reads the whole list.",
        )],
    );
    assert_errors(
        &manifest_with(json!({ "cashflow": cashflow, "rows": rows })),
        &[
            (
                "data.cashflow.paginate",
                "GET /analytics/cashflow is not a paginated list, so it takes no paginate.",
            ),
            (
                "data.rows.params.limit",
                "paginate \"all\" reads the whole list, so it takes no limit.",
            ),
        ],
    );
}

#[test]
fn each_call_is_named_with_a_javascript_identifier() {
    for key in ["by month", "1st", "__proto__", "default", "constructor"] {
        assert_errors(
            &manifest_with(json!({ key: { "endpoint": "GET /labels" } })),
            &[(
                &format!("data.{key}"),
                &format!(
                    "The data key \"{key}\" must be a JavaScript identifier that is not a reserved word, such as \"spending\": the widget reads it from useWidgetData()."
                ),
            )],
        );
    }
}

#[test]
fn the_parameters_of_every_registered_endpoint_are_known() {
    let aggregate = find("GET /analytics/aggregate").expect("the endpoint");
    for (name, kind) in [
        ("space", ParameterKind::Value),
        ("group_by", ParameterKind::List),
        ("from", ParameterKind::Value),
        ("label_ids", ParameterKind::List),
    ] {
        assert_eq!(aggregate.parameter(name), Some(kind), "{name}");
    }
    assert_eq!(
        find("GET /accounts/{account}/balances")
            .expect("the endpoint")
            .parameters,
        [
            ("account", ParameterKind::Value),
            ("space", ParameterKind::Value),
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
        ]
    );
    assert!(
        find("GET /analytics/credit-card-usage")
            .expect("the endpoint")
            .parameters
            .is_empty()
    );
}

#[test]
fn the_allowed_sizes_must_include_its_own() {
    let mut manifest = manifest_with(json!({ "labels": { "endpoint": "GET /labels" } }));
    manifest["size"] =
        json!({ "width": "1/3", "height": "l", "allowed_widths": ["1/2", "1/1"], "allowed_heights": ["m"] });

    assert_errors(
        &manifest,
        &[
            (
                "size.allowed_widths",
                "The size.allowed_widths must include the widget's own width, 1/3.",
            ),
            (
                "size.allowed_heights",
                "The size.allowed_heights must include the widget's own height, l.",
            ),
        ],
    );
}
