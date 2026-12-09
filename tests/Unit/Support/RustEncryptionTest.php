<?php

use Illuminate\Encryption\Encrypter;

/**
 * The Rust backend writes encrypted columns (`encrypted` casts, Fortify's two-factor secrets) that
 * this app must keep reading: `rust/tests/fixtures/encrypted-by-rust.json` holds payloads Rust
 * encrypted with a test key (`rust/tests/encryption.rs` checks the other direction).
 */
function rustEncryptedFixture(): array
{
    return json_decode((string) file_get_contents(__DIR__.'/../../../rust/tests/fixtures/encrypted-by-rust.json'), true);
}

function rustFixtureEncrypter(): Encrypter
{
    return new Encrypter(base64_decode(substr(rustEncryptedFixture()['key'], strlen('base64:'))), 'aes-256-cbc');
}

it('decrypts a string Rust encrypted', function () {
    $fixture = rustEncryptedFixture()['string'];

    expect(rustFixtureEncrypter()->decryptString($fixture['payload']))->toBe($fixture['plaintext']);
});

it('decrypts a value Rust serialized and encrypted as encrypt() does', function () {
    $fixture = rustEncryptedFixture()['serialized'];

    expect(rustFixtureEncrypter()->decrypt($fixture['payload']))->toBe($fixture['plaintext']);
});

it('decrypts a JSON list Rust encrypted as an encrypted:array column', function () {
    $fixture = rustEncryptedFixture()['array'];

    expect(json_decode(rustFixtureEncrypter()->decryptString($fixture['payload']), true))->toBe($fixture['plaintext']);
});
