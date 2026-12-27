<?php

/*
 * The Coinbase keys the `*-coinbase-*-by-php.php` generators sign with, and what they record of the
 * JWT a request carries. A key is a CDP key name (`organizations/{org}/apiKeys/{id}`) with a P-256
 * key in PEM (PKCS#8, SEC1, with CRLF line ends, with text around it, or one OpenSSL can't read),
 * an Ed25519 key id (a UUID) with its 64-byte secret in base64 (standard, URL-safe without padding,
 * the last line of a longer text, too short, or nothing but padding), or a name with the other
 * kind's key. Each carries its public half, in hex, when it has one: the JWT's signature is checked
 * against it.
 */

use Firebase\JWT\JWT;
use Firebase\JWT\Key;
use Illuminate\Http\Client\Request as ClientRequest;

/**
 * A random Coinbase key, keyed `name`, `secret`, `public` (hex, or null) and `public_pem` (ES256).
 *
 * @return array{name: string, secret: string, public: ?string, public_pem: ?string}
 */
function coinbaseKey(Closure $pick, int $number): array
{
    $organization = "organizations/org-{$number}/apiKeys/key-{$number}";
    $uuid = sprintf('%08x-0000-4000-8000-%012x', $number, mt_rand(0, 0xFFFFFF));
    [$pkcs8, $sec1, $ecPublic, $publicPem] = coinbaseEcKey();
    [$ed25519, $edPublic] = coinbaseEd25519Key();
    $unreadable = "-----BEGIN EC PRIVATE KEY-----\nFAKEKEY\n-----END EC PRIVATE KEY-----";

    return $pick([
        ['name' => $organization, 'secret' => $pkcs8, 'public' => $ecPublic, 'public_pem' => $publicPem],
        ['name' => $organization, 'secret' => $pkcs8, 'public' => $ecPublic, 'public_pem' => $publicPem],
        ['name' => $organization, 'secret' => $pkcs8, 'public' => $ecPublic, 'public_pem' => $publicPem],
        ['name' => $organization, 'secret' => $pkcs8, 'public' => $ecPublic, 'public_pem' => $publicPem],
        ['name' => $organization, 'secret' => $sec1, 'public' => $ecPublic, 'public_pem' => $publicPem],
        ['name' => $organization, 'secret' => $sec1, 'public' => $ecPublic, 'public_pem' => $publicPem],
        ['name' => $organization, 'secret' => str_replace("\n", "\r\n", $sec1), 'public' => $ecPublic, 'public_pem' => $publicPem],
        ['name' => $organization, 'secret' => "My key:\n{$sec1}\nthanks", 'public' => $ecPublic, 'public_pem' => $publicPem],
        ['name' => $organization, 'secret' => str_replace("\n", '\n', $sec1), 'public' => null, 'public_pem' => null],
        ['name' => $organization, 'secret' => $unreadable, 'public' => null, 'public_pem' => null],
        ['name' => $organization, 'secret' => base64_encode($ed25519), 'public' => null, 'public_pem' => null],
        ['name' => $uuid, 'secret' => base64_encode($ed25519), 'public' => $edPublic, 'public_pem' => null],
        ['name' => $uuid, 'secret' => base64_encode($ed25519), 'public' => $edPublic, 'public_pem' => null],
        ['name' => $uuid, 'secret' => base64_encode($ed25519), 'public' => $edPublic, 'public_pem' => null],
        ['name' => $uuid, 'secret' => JWT::urlsafeB64Encode($ed25519), 'public' => $edPublic, 'public_pem' => null],
        ['name' => $uuid, 'secret' => "Ed25519 secret\n".base64_encode($ed25519)."\n", 'public' => $edPublic, 'public_pem' => null],
        ['name' => $uuid, 'secret' => base64_encode(substr($ed25519, 0, 32)), 'public' => null, 'public_pem' => null],
        ['name' => $uuid, 'secret' => '=============================================', 'public' => null, 'public_pem' => null],
        ['name' => $uuid, 'secret' => $pkcs8, 'public' => null, 'public_pem' => null],
        ['name' => $uuid, 'secret' => $unreadable, 'public' => null, 'public_pem' => null],
    ]);
}

/**
 * A fresh P-256 key: as `openssl_pkey_export()` writes it (PKCS#8), as a SEC1 `EC PRIVATE KEY`
 * naming its curve, its public point in hex, and its public key in PEM.
 *
 * @return array{0: string, 1: string, 2: string, 3: string}
 */
function coinbaseEcKey(): array
{
    $key = openssl_pkey_new(['private_key_type' => OPENSSL_KEYTYPE_EC, 'curve_name' => 'prime256v1']);
    openssl_pkey_export($key, $pkcs8);
    $details = openssl_pkey_get_details($key);
    $pad = fn (string $bytes): string => str_pad($bytes, 32, "\x00", STR_PAD_LEFT);
    $point = "\x04".$pad($details['ec']['x']).$pad($details['ec']['y']);
    $sec1 = "\x30\x77\x02\x01\x01\x04\x20".$pad($details['ec']['d'])
        ."\xa0\x0a\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07"
        ."\xa1\x44\x03\x42\x00".$point;
    $sec1 = "-----BEGIN EC PRIVATE KEY-----\n".chunk_split(base64_encode($sec1), 64, "\n")."-----END EC PRIVATE KEY-----\n";

    return [$pkcs8, $sec1, bin2hex($point), $details['key']];
}

/**
 * An Ed25519 key from the seeded generator: libsodium's 64-byte secret, and its public half in hex.
 *
 * @return array{0: string, 1: string}
 */
function coinbaseEd25519Key(): array
{
    $seed = implode('', array_map(fn (): string => chr(mt_rand(0, 255)), range(1, 32)));
    $pair = sodium_crypto_sign_seed_keypair($seed);

    return [sodium_crypto_sign_secretkey($pair), bin2hex(sodium_crypto_sign_publickey($pair))];
}

/**
 * What a request's JWT says, and whether its signature verifies with the key's public half; null
 * without one. The nonce and the times are each request's own: only their shape is kept.
 *
 * @param  array{public: ?string, public_pem: ?string}|null  $key
 * @return array<string, mixed>|null
 */
function jwtOf(ClientRequest $request, ?array $key): ?array
{
    $token = substr($request->header('Authorization')[0] ?? '', strlen('Bearer '));
    $parts = explode('.', $token);
    if (count($parts) !== 3) {
        return null;
    }
    $header = json_decode(JWT::urlsafeB64Decode($parts[0]), true);
    $claims = json_decode(JWT::urlsafeB64Decode($parts[1]), true);
    try {
        $verified = match ($header['alg'] ?? null) {
            'ES256' => $key['public_pem'] !== null && JWT::decode($token, new Key($key['public_pem'], 'ES256')) !== null,
            'EdDSA' => $key['public'] !== null && JWT::decode($token, new Key(base64_encode(hex2bin($key['public'])), 'EdDSA')) !== null,
            default => false,
        };
    } catch (Throwable) {
        $verified = false;
    }

    return [
        'header' => array_keys($header),
        'typ' => $header['typ'] ?? null,
        'alg' => $header['alg'] ?? null,
        'kid' => $header['kid'] ?? null,
        'nonce' => preg_match('/^[0-9a-f]{32}$/', $header['nonce'] ?? '') === 1,
        'claims' => array_keys($claims),
        'sub' => $claims['sub'] ?? null,
        'iss' => $claims['iss'] ?? null,
        'uri' => $claims['uri'] ?? null,
        'ttl' => ($claims['exp'] ?? 0) - ($claims['nbf'] ?? 0),
        'fresh' => abs(($claims['nbf'] ?? 0) - time()) <= 30,
        'verified' => $verified,
    ];
}
