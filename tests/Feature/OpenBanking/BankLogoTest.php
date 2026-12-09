<?php

use App\Support\BankLogo;

test('logos from the configured logo hosts are accepted', function (string $logo) {
    expect(BankLogo::isAccepted($logo))->toBeTrue()
        ->and(BankLogo::acceptedOrNull($logo))->toBe($logo);
})->with([
    'enablebanking' => 'https://enablebanking.com/brands/ES/Abanca/',
    'gocardless cdn' => 'https://cdn-logos.gocardless.com/ais/BBVA_BBVAESMM.png',
    'own storage' => 'https://whisper.money/storage/banks/logos/bank.png',
    'institution icons bucket' => 'https://storage.googleapis.com/gc-prd-institution_icons-production/bank_uk',
    'host in upper case' => 'https://EnableBanking.com/brands/ES/Abanca/',
    'locally served logo' => '/images/banks/logos/bbva.png',
]);

test('logos outside the configured logo hosts are dropped', function (?string $logo) {
    expect(BankLogo::isAccepted($logo))->toBeFalse()
        ->and(BankLogo::acceptedOrNull($logo))->toBeNull();
})->with([
    'null' => null,
    'empty' => '',
    'other host' => 'https://example.com/logo.png',
    'subdomain of a listed host' => 'https://cdn.enablebanking.com/logo.png',
    'listed host as a suffix' => 'https://notenablebanking.com/logo.png',
    'plain http' => 'http://enablebanking.com/brands/ES/Abanca/',
    'explicit port' => 'https://enablebanking.com:8443/brands/ES/Abanca/',
    'credentials in the url' => 'https://user@enablebanking.com/brands/ES/Abanca/',
    'other bucket on the same host' => 'https://storage.googleapis.com/another-bucket/logo.png',
    'leaving the bucket prefix' => 'https://storage.googleapis.com/gc-prd-institution_icons-production/../another-bucket/logo.png',
    'leaving the bucket prefix, encoded' => 'https://storage.googleapis.com/gc-prd-institution_icons-production/%2e%2e/another-bucket/logo.png',
    'other local path' => '/storage/logo.png',
    'leaving the local logos folder' => '/images/banks/logos/../../favicon.ico',
    'protocol-relative url' => '//example.com/logo.png',
    'not a url' => 'logo.png',
    'data url' => 'data:image/png;base64,AAAA',
]);

test('the logo host list comes from config', function () {
    config(['banking.logo_hosts' => ['logos.example.org' => '/brands/']]);

    expect(BankLogo::isAccepted('https://logos.example.org/brands/bank.png'))->toBeTrue()
        ->and(BankLogo::isAccepted('https://logos.example.org/other/bank.png'))->toBeFalse()
        ->and(BankLogo::isAccepted('https://enablebanking.com/brands/ES/Abanca/'))->toBeFalse();
});

test('logos uploaded to this app are accepted whatever its host', function () {
    config(['filesystems.disks.public.url' => 'http://whisper.test/storage']);

    expect(BankLogo::isAccepted('http://whisper.test/storage/banks/logos/bank.png'))->toBeTrue()
        ->and(BankLogo::isAccepted('http://whisper.test/storage/other/bank.png'))->toBeFalse()
        ->and(BankLogo::isAccepted('http://whisper.test/storage/banks/logos/../../secret.png'))->toBeFalse();
});
