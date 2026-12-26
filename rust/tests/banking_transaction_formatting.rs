//! The unit tests of what an imported bank transaction is keyed and called by:
//! `TransactionFingerprintTest.php`, `TransactionSettlementTest.php`,
//! `TransactionDescriptionFormatterTest.php`, `BbvaFormatterTest.php`,
//! `RemittanceTagFormatterTest.php` and `TransactionCounterpartyExtractorTest.php`.

use app::services::banking::transaction_description::{self, counterparties};
use app::services::banking::transaction_fingerprint::for_transaction;
use app::services::banking::transaction_settlement::{canonical_card_code, is_unsettled};
use serde_json::{Value, json};

/// A card payment as Enable Banking sends one, with `overrides` merged in recursively.
fn payload(overrides: &Value) -> Value {
    let mut payload = json!({
        "transaction_id": null,
        "entry_reference": null,
        "status": "OTHR",
        "booking_date": "2025-05-12",
        "value_date": null,
        "transaction_date": "2025-05-12",
        "transaction_amount": { "amount": "59.61", "currency": "USD" },
        "credit_debit_indicator": "DBIT",
        "creditor": { "name": "MoonPay*Phantom 2880" },
        "debtor": { "name": null },
        "creditor_account": { "iban": null, "other": { "identification": null } },
        "debtor_account": { "iban": null, "other": { "identification": "487104XXXXXX1158" } },
        "bank_transaction_code": { "code": "CCRD", "sub_code": "POSD" },
        "reference_number": null,
        "remittance_information": [],
    });
    merge(&mut payload, overrides);

    payload
}

/// `array_replace_recursive()`.
fn merge(base: &mut Value, overrides: &Value) {
    for (key, value) in overrides.as_object().into_iter().flatten() {
        match (base.get_mut(key), value) {
            (Some(existing @ Value::Object(_)), Value::Object(_)) => merge(existing, value),
            _ => {
                base[key] = value.clone();
            }
        }
    }
}

fn fingerprint(data: &Value, bank: Option<&str>, country: Option<&str>) -> String {
    for_transaction(data, bank, country).expect("a fingerprint")
}

fn plain(data: &Value) -> String {
    fingerprint(data, None, None)
}

#[test]
fn the_banks_ids_key_a_transaction_whatever_else_changes() {
    let by_id = payload(&json!({ "transaction_id": "txn-123", "entry_reference": "entry-456" }));
    let changed = payload(&json!({
        "transaction_id": "txn-123",
        "entry_reference": "different-entry",
        "booking_date": "2025-05-13",
        "status": "BOOK",
        "transaction_amount": { "amount": "999.99", "currency": "USD" },
    }));
    assert_eq!(plain(&by_id), plain(&changed));

    let by_reference = payload(&json!({ "entry_reference": "entry-456" }));
    let changed = payload(&json!({
        "entry_reference": "entry-456",
        "booking_date": "2025-05-13",
        "creditor": { "name": "Different Merchant" },
    }));
    assert_eq!(plain(&by_reference), plain(&changed));

    // A bank with stable ids keeps keying on them.
    let other = payload(&json!({ "entry_reference": "entry-789" }));
    assert_eq!(
        fingerprint(&by_reference, Some("BBVA"), None),
        fingerprint(&changed, Some("BBVA"), None)
    );
    assert_ne!(
        fingerprint(&by_reference, Some("BBVA"), None),
        fingerprint(&other, Some("BBVA"), None)
    );
}

#[test]
fn a_positional_reference_is_no_key_but_anything_else_is() {
    assert_eq!(
        plain(&payload(&json!({}))),
        plain(&payload(&json!({ "entry_reference": "2025-05-12.0" })))
    );

    for reference in ["2025-05-12", "2025-05-12.0.1", "REF-2025-05-12.0", "2025-05-12."] {
        let with_reference = payload(&json!({ "entry_reference": reference }));
        let other_content =
            payload(&json!({ "entry_reference": reference, "creditor": { "name": "Different Merchant" } }));
        assert_eq!(plain(&with_reference), plain(&other_content), "{reference}");
    }
}

#[test]
fn the_content_hash_ignores_the_status_and_settlement_dates_but_not_the_booking_date() {
    let pending = payload(&json!({ "status": "PDNG", "value_date": null, "transaction_date": "2025-05-12" }));
    let settled = payload(&json!({ "status": "BOOK", "value_date": "2025-05-14", "transaction_date": "2025-05-13" }));
    assert_eq!(plain(&pending), plain(&settled));

    assert_ne!(
        plain(&payload(&json!({}))),
        plain(&payload(&json!({ "booking_date": "2025-05-13" })))
    );
}

#[test]
fn n26_is_keyed_on_content_alone() {
    let pending = payload(&json!({
        "entry_reference": "95d1119e-92d2-11f1-a38e-4d2ca6090c88",
        "booking_date": "2026-08-08",
        "transaction_amount": { "amount": "13.80", "currency": "EUR" },
        "creditor": { "name": "EL QUEMAITO" },
        "bank_transaction_code": { "code": "MCRD", "sub_code": "UPCT" },
    }));
    let mut settled = pending.clone();
    settled["entry_reference"] = json!("95d11175-92d2-11f1-822e-49adef1560a6");
    settled["bank_transaction_code"] = json!({ "code": "CCRD", "sub_code": "POSD" });
    assert_eq!(
        fingerprint(&pending, Some("N26"), None),
        fingerprint(&settled, Some("N26"), None)
    );
    assert_ne!(plain(&pending), plain(&settled));

    let mut without_reference = settled.clone();
    without_reference["entry_reference"] = Value::Null;
    assert_eq!(
        fingerprint(&settled, Some("N26"), None),
        fingerprint(&without_reference, Some("N26"), None)
    );

    for country in [Some("DE"), Some("ES"), None] {
        let mut refetched = settled.clone();
        refetched["entry_reference"] = json!("another-reference");
        assert_eq!(
            fingerprint(&settled, Some("N26"), country),
            fingerprint(&refetched, Some("N26"), country)
        );
    }
}

#[test]
fn bankinter_is_keyed_on_content_in_portugal_only() {
    let first = payload(&json!({ "entry_reference": "000000000000777TAB040033469143" }));
    let second = payload(&json!({ "entry_reference": "000000000000777TAB040033472126" }));

    assert_eq!(
        fingerprint(&first, Some("Bankinter"), Some("PT")),
        fingerprint(&second, Some("Bankinter"), Some("PT"))
    );
    for country in [Some("ES"), None] {
        assert_ne!(
            fingerprint(&first, Some("Bankinter"), country),
            fingerprint(&second, Some("Bankinter"), country)
        );
    }
}

#[test]
fn only_an_unsettled_status_holds_a_delivery_back() {
    for status in ["PDNG", "HOLD", "SCHD", "CNCL", "RJCT"] {
        assert!(is_unsettled(&json!({ "status": status })), "{status}");
    }
    for data in [
        json!({ "status": "BOOK" }),
        json!({ "status": "OTHR" }),
        json!({}),
        json!({ "status": "pdng" }),
    ] {
        assert!(!is_unsettled(&data), "{data}");
    }
}

#[test]
fn only_the_un_posted_card_code_is_canonicalized() {
    let code = |code: &str, sub_code: &str| [code.to_owned(), sub_code.to_owned()];

    assert_eq!(canonical_card_code(code("MCRD", "UPCT")), code("CCRD", "POSD"));
    for kept in [
        code("CCRD", "POSD"),
        code("PMNT", "RCDT"),
        code("MCRD", "RCDT"),
        code("PMNT", "UPCT"),
        code("", ""),
    ] {
        assert_eq!(canonical_card_code(kept.clone()), kept);
    }
}

fn formatted(description: &str, bank: Option<&str>) -> (String, Option<String>) {
    let formatted = transaction_description::format(description, bank);

    (formatted.description, formatted.original_description)
}

#[test]
fn bbva_formats_only_its_own_shouted_descriptions() {
    for bank in ["BBVA", "bbva", "Bbva"] {
        assert_eq!(formatted("ADEUDO", Some(bank)).0, "Adeudo", "{bank}");
    }
    for bank in [Some("ING"), Some("Santander"), None] {
        assert_eq!(
            formatted("ADEUDO DE ENDESA", bank),
            ("ADEUDO DE ENDESA".to_owned(), None),
            "{bank:?}"
        );
    }
    assert_eq!(
        formatted("ADEUDO DE ENDESA // PAGO SEPA", Some("BBVA")),
        (
            "Adeudo de Endesa / Pago SEPA".to_owned(),
            Some("ADEUDO DE ENDESA // PAGO SEPA".to_owned())
        )
    );
    assert_eq!(
        formatted("Already Nice Description", Some("BBVA")),
        ("Already Nice Description".to_owned(), None)
    );
}

#[test]
fn bbva_title_cases_keeping_acronyms_company_suffixes_and_references() {
    let bbva = |description: &str| formatted(description, Some("BBVA")).0;

    assert_eq!(
        bbva(
            "ADEUDO DE ENDESA // PAGO DE ADEUDO DIRECTO SEPA // N 2026041001476680 ENDESA ENERGIA S.A.                  CPVR"
        ),
        "Adeudo de Endesa / Pago de Adeudo Directo SEPA / N 2026041001476680 Endesa Energia S.A. CPVR"
    );
    let acronyms = bbva("TRANSFERENCIA SEPA BIZUM ATM");
    assert!(
        ["SEPA", "BIZUM", "ATM"]
            .iter()
            .all(|acronym| acronyms.contains(acronym))
    );
    assert!(bbva("PAGO A ENDESA ENERGIA SA").contains("S.A."));
    assert_eq!(
        bbva("PAGO DE LA FACTURA // DE LOS SERVICIOS"),
        "Pago de la Factura / De los Servicios"
    );
    let segments = bbva("DE LA CUENTA // EN EL BANCO");
    assert!(segments.starts_with("De la") && segments.contains("/ En el"));
    assert!(bbva("TRANSFERENCIA N 2026041001476680 PARA EMPRESA").contains("N 2026041001476680"));
    assert!(!bbva("PAGO    DE    SERVICIOS").contains("  "));
    assert_eq!(bbva("Grocery Store Purchase"), "Grocery Store Purchase");
    assert_eq!(bbva("CONCEPTO // // DETALLE"), "Concepto / Detalle");
}

#[test]
fn the_remittance_tag_is_stripped_whatever_the_bank() {
    for bank in [Some("Bankinter"), Some("Unicaja Banco"), None, Some("BBVA")] {
        assert_eq!(
            formatted("/TXT/D|BAR CONO", bank),
            ("BAR CONO".to_owned(), Some("/TXT/D|BAR CONO".to_owned())),
            "{bank:?}"
        );
    }
    assert_eq!(formatted("/TXT/D|ADEUDO DE ENDESA", Some("BBVA")).0, "ADEUDO DE ENDESA");
    for untagged in ["BAR CONO", "PAGO BIZUM A /TXT/"] {
        assert_eq!(formatted(untagged, Some("Bankinter")), (untagged.to_owned(), None));
    }
}

#[test]
fn the_remittance_tag_formatter_strips_markers_dates_and_padding() {
    let cases = [
        ("/TXT/D|SumUp *GELATERIA SALV", "SumUp *GELATERIA SALV"),
        ("/TXT/D|APARCA & GO S.L.", "APARCA & GO S.L."),
        ("/TXT/H|PAGO BIZUM DE VICTORIA MOLLFU", "PAGO BIZUM DE VICTORIA MOLLFU"),
        (
            "/TXT/H|TRANSF NOMI /AIGUA DE RIGAT, S",
            "TRANSF NOMI /AIGUA DE RIGAT, S",
        ),
        ("/TXT/Amazon.es MP", "Amazon.es MP"),
        ("/TXT/EL CLANDESTI 27/07/26|20260803", "EL CLANDESTI"),
        ("/TXT/CONDIS SANT JUST DESV07/07/26|20260714", "CONDIS SANT JUST DESV"),
        ("/TXT/WWW.AMAZON 06/07/26|20260713", "WWW.AMAZON"),
        ("/TXT/RECIBO MES TARJETA|20260806", "RECIBO MES TARJETA"),
        (
            "/TXT/PROCESO DEL PROGRAMA: SATD066|20260720",
            "PROCESO DEL PROGRAMA: SATD066",
        ),
        (
            "/TXT/D|TRANS INM/ VICTORIA|MOLLFULLEDA",
            "TRANS INM/ VICTORIA|MOLLFULLEDA",
        ),
        ("/TXT/D|#RECOBRO RECIBO VISA", "RECOBRO RECIBO VISA"),
        ("/TXT/D|PAGO   BIZUM A  MARC ORTEGA  ", "PAGO BIZUM A MARC ORTEGA"),
        // Nothing left after stripping: the original stays.
        ("/TXT/", "/TXT/"),
        ("/TXT/D|", "/TXT/D|"),
        ("/TXT/ 27/07/26|20260803", "/TXT/ 27/07/26|20260803"),
    ];

    for (input, expected) in cases {
        assert_eq!(formatted(input, None).0, expected, "{input}");
    }
}

#[test]
fn counterparty_names_are_cleaned_and_masked_ones_dropped() {
    let names = counterparties(&json!({
        "creditor": { "name": "VICTOR;FALCON;RUIZ" },
        "debtor": { "name": "ACME;;PAYROLL" },
    }));
    assert_eq!(
        names,
        (Some("VICTOR FALCON RUIZ".to_owned()), Some("ACME PAYROLL".to_owned()))
    );

    let masked = counterparties(&json!({ "creditor": { "name": "*****" }, "debtor": { "name": " ; * ; * ; " } }));
    assert_eq!(masked, (None, None));
}
