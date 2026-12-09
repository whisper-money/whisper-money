<?php

use App\Services\Parity\Score\InventoryDomain;
use App\Services\Parity\Score\TestOutcome;
use App\Services\Parity\Score\TestResults;

it('combines the outcomes of a test across dataset rows and shards: a failure wins, then a pass', function (TestOutcome $a, TestOutcome $b, TestOutcome $combined) {
    expect($a->combine($b))->toBe($combined)
        ->and($b->combine($a))->toBe($combined);
})->with([
    [TestOutcome::Passed, TestOutcome::Failed, TestOutcome::Failed],
    [TestOutcome::Skipped, TestOutcome::Failed, TestOutcome::Failed],
    [TestOutcome::Passed, TestOutcome::Skipped, TestOutcome::Passed],
    [TestOutcome::Skipped, TestOutcome::Skipped, TestOutcome::Skipped],
]);

it('reads cargo test results in its human output and in libtest JSON alike', function (string $file) {
    $results = TestResults::fromCargo([base_path("tests/Fixtures/Parity/Score/{$file}")]);

    expect($results->outcome('money::tests::it_formats'))->toBe(TestOutcome::Passed)
        ->and($results->outcome('money::tests::it_rounds'))->toBe(TestOutcome::Failed)
        ->and($results->outcome('money::tests::it_is_slow'))->toBe(TestOutcome::Skipped)
        ->and($results->ids())->toHaveCount(3);
})->with(['cargo-test.txt', 'cargo-test.json']);

it('reads a Pest JUnit report into test IDs, one per test whatever its dataset rows', function () {
    $results = TestResults::fromJunit([base_path('tests/Fixtures/Parity/Score/rust-junit-1.xml')]);

    expect($results->outcome('tests/Feature/AFeatureTest.php::group > it nests'))->toBe(TestOutcome::Passed)
        ->and($results->outcome('tests/Feature/AFeatureTest.php::it has rows'))->toBe(TestOutcome::Failed)
        ->and($results->outcome('tests/Feature/AFeatureTest.php::it is waived'))->toBe(TestOutcome::Failed)
        ->and($results->outcome('tests/Unit/AUnitTest.php::it is ported'))->toBe(TestOutcome::Skipped)
        ->and($results->outcome('tests/Feature/AFeatureTest.php::it is missing from the Rust run'))->toBeNull();
});

it('places an inventory item in a domain from the file it is declared in', function (string $source, string $domain) {
    expect(InventoryDomain::of($source))->toBe($domain);
})->with([
    ['app/Http/Controllers/AccountController.php:12', 'Http/Controllers'],
    ['app/Http/Controllers/Api/V1/AccountController.php:12', 'Http/Controllers/Api'],
    ['app/Http/Requests/Settings/UpdateRequest.php:3', 'Http/Requests/Settings'],
    ['app/Services/Banking/Sync/EnableBankingSyncer.php:40', 'Services/Banking'],
    ['app/Services/CurrencyOptions.php:9', 'Services'],
    ['app/Jobs/SyncBankingConnectionJob.php:1', 'Jobs'],
    ['vendor/laravel/fortify/src/Http/Controllers/X.php:5', 'vendor/laravel/fortify'],
    ['routes/web.php:30', 'routes'],
    ['bootstrap/app.php:12', 'bootstrap'],
    ['artisan:1', '(root)'],
]);
