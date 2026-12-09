//! Rust reads what PHP encrypts with APP_KEY, and writes what PHP reads (`tests/Unit/Support/
//! RustEncryptionTest.php` decrypts `tests/fixtures/encrypted-by-rust.json`).

use laravel::crypt::{Cipher, Encrypter};

use app::support::crypt::{decrypt_serialized_with, encrypt_serialized_with};

/// The test key both suites use: `base64_encode('whisper-money-parity-test-key-32')`.
const KEY: &str = "base64:d2hpc3Blci1tb25leS1wYXJpdHktdGVzdC1rZXktMzI=";

/// `Crypt::encryptString('sk_live_Ñandú/secret+token')`, the payload of an `encrypted` cast column
/// such as `banking_connections.api_token`, written by PHP 8.5 with [`KEY`].
const PHP_ENCRYPTED_STRING: &str = "eyJpdiI6ImxQN1FDZ2kzUlY3ZWNYbVZPbHBqb2c9PSIsInZhbHVlIjoicktxbklMYU1GR0dTT1hMZnFUVmlRRTQzb1g0TDZyNkl3QStQMXVwQ1NrOD0iLCJtYWMiOiJhYTNjYWQxYmExMDMwNzBjZTNmNDllODE1YjAyMWZiY2MzYzZiZDA3OWY4ZTM3OWU1ZTRkNzE3NDY4ZWQxYjcyIiwidGFnIjoiIn0=";

/// `encrypt('JBSWY3DPEHPK3PXP')`, serialized first, as Fortify stores `users.two_factor_secret`.
const PHP_ENCRYPTED_SERIALIZED: &str = "eyJpdiI6IldUbFkwNTZtWnY4dVUzR09tOWxOVUE9PSIsInZhbHVlIjoiOUdGR3dWbnR3cDdnajcyUk9jN1pzeDFBMUdQY09UdU1ERXhsYXo1YmR1OD0iLCJtYWMiOiIyMjYyMTUxMDAwY2QzNTQ1Njc3YTZjM2Y4YmE2ZDIwNzMxYWY0Mjc4OGViNzZhODk1ZDdhNjc5MWUyZThhYWNlIiwidGFnIjoiIn0=";

/// `Crypt::encryptString(json_encode(['a1b2-c3d4', 'e5f6-g7h8']))`, an `encrypted:array` column.
const PHP_ENCRYPTED_JSON: &str = "eyJpdiI6IlU1dmNzMFNSbkg4dnczdUsxN3F0R1E9PSIsInZhbHVlIjoiYnI4VnFxc0JzejdPVG9LanZiVVlLUWVEMThOaFhRZ1MyYkw5MWtGeWFUdz0iLCJtYWMiOiIzNmM0YTQ0NmZhNjBjZjU4N2NkNTMxYzNmODQzMGZjODU1ZGFkMzA1NGEzNTRlNjg3NzE4OTE3Y2E5ZjhhMjc5IiwidGFnIjoiIn0=";

fn encrypter() -> Encrypter {
    Encrypter::new(KEY, Cipher::Aes256Cbc).expect("the test key is a valid AES-256 key")
}

fn rust_fixture() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/encrypted-by-rust.json")).expect("the fixture is JSON")
}

#[test]
fn a_string_php_encrypted_decrypts() {
    assert_eq!(
        encrypter().decrypt_string(PHP_ENCRYPTED_STRING).unwrap(),
        "sk_live_Ñandú/secret+token"
    );
}

#[test]
fn a_value_php_encrypted_after_serializing_it_decrypts() {
    assert_eq!(
        decrypt_serialized_with(&encrypter(), PHP_ENCRYPTED_SERIALIZED).unwrap(),
        "JBSWY3DPEHPK3PXP"
    );
}

#[test]
fn a_json_list_php_encrypted_decrypts() {
    let codes: Vec<String> = encrypter().decrypt(PHP_ENCRYPTED_JSON).unwrap();

    assert_eq!(codes, ["a1b2-c3d4", "e5f6-g7h8"]);
}

#[test]
fn a_payload_php_encrypted_with_another_key_is_refused() {
    let other = Encrypter::new(Encrypter::generate_key(Cipher::Aes256Cbc), Cipher::Aes256Cbc).unwrap();

    assert!(other.decrypt_string(PHP_ENCRYPTED_STRING).is_err());
}

#[test]
fn rust_writes_the_payload_shape_php_reads() {
    let payload = encrypter().encrypt_string("secret").unwrap();
    let json: serde_json::Value = serde_json::from_slice(&base64_decode(&payload)).unwrap();
    let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();

    assert_eq!(keys, ["iv", "value", "mac", "tag"]);
    assert_eq!(json["tag"], "");
    assert_eq!(json["mac"].as_str().unwrap().len(), 64);
}

#[test]
fn the_fixture_php_decrypts_holds_what_rust_encrypted() {
    let fixture = rust_fixture();
    let encrypter = Encrypter::new(fixture["key"].as_str().unwrap(), Cipher::Aes256Cbc).unwrap();

    assert_eq!(
        encrypter
            .decrypt_string(fixture["string"]["payload"].as_str().unwrap())
            .unwrap(),
        fixture["string"]["plaintext"]
    );
    assert_eq!(
        decrypt_serialized_with(&encrypter, fixture["serialized"]["payload"].as_str().unwrap()).unwrap(),
        fixture["serialized"]["plaintext"]
    );
    assert_eq!(
        encrypter
            .decrypt::<serde_json::Value>(fixture["array"]["payload"].as_str().unwrap())
            .unwrap(),
        fixture["array"]["plaintext"]
    );
}

#[test]
fn a_serialized_value_round_trips() {
    let payload = encrypt_serialized_with(&encrypter(), "Ñandú").unwrap();

    assert_eq!(decrypt_serialized_with(&encrypter(), &payload).unwrap(), "Ñandú");
}

/// Standard base64, which the payload is, without pulling a crate in for the test.
fn base64_decode(encoded: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0;

    for byte in encoded.bytes().filter(|byte| *byte != b'=') {
        let value = ALPHABET.iter().position(|candidate| *candidate == byte).unwrap() as u32;
        buffer = (buffer << 6) | value;
        bits += 6;

        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
        }
    }

    bytes
}
