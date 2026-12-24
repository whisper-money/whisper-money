<?php

use App\Services\Parity\Score\ExercisedTests;
use App\Services\Parity\Score\InvalidScoreInputException;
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
    $results = TestResults::fromCargo([__DIR__."/../../Fixtures/Parity/Score/{$file}"]);

    expect($results->outcome('money::tests::it_formats'))->toBe(TestOutcome::Passed)
        ->and($results->outcome('money::tests::it_rounds'))->toBe(TestOutcome::Failed)
        ->and($results->outcome('money::tests::it_is_slow'))->toBe(TestOutcome::Skipped)
        ->and($results->ids())->toHaveCount(3);
})->with(['cargo-test.txt', 'cargo-test.json']);

it('reads a should_panic test by its name, as libtest JSON gives it', function () {
    $results = TestResults::fromCargo([__DIR__.'/../../Fixtures/Parity/Score/cargo-test-should-panic.txt']);

    expect($results->ids())->toBe(['cursor::tests::it_requires_an_order', 'cursor::tests::it_refuses_a_gap'])
        ->and($results->outcome('cursor::tests::it_requires_an_order'))->toBe(TestOutcome::Passed)
        ->and($results->outcome('cursor::tests::it_refuses_a_gap'))->toBe(TestOutcome::Failed);
});

it('names the tests of rust/tests/ without the module of their file, and unit tests in full', function () {
    $results = TestResults::fromCargo([__DIR__.'/../../Fixtures/Parity/Score/cargo-test-binaries.txt']);

    expect($results->ids())->toBe(['money::tests::it_formats', 'it_lists', 'newsletters::service::it_sends', 'it_repeats'])
        ->and($results->outcome('it_repeats'))->toBe(TestOutcome::Failed);
});

it('reads a Pest JUnit report into test IDs, one per test whatever its dataset rows', function () {
    $results = TestResults::fromJunit([__DIR__.'/../../Fixtures/Parity/Score/rust-junit-1.xml']);

    expect($results->outcome('tests/Feature/AFeatureTest.php::group > it nests'))->toBe(TestOutcome::Passed)
        ->and($results->outcome('tests/Feature/AFeatureTest.php::it has rows'))->toBe(TestOutcome::Failed)
        ->and($results->outcome('tests/Feature/AFeatureTest.php::it is waived'))->toBe(TestOutcome::Failed)
        ->and($results->outcome('tests/Unit/AUnitTest.php::it is ported'))->toBe(TestOutcome::Skipped)
        ->and($results->outcome('tests/Feature/AFeatureTest.php::it is missing from the Rust run'))->toBeNull();
});

it('reads the rust-mode sidecars: a test is exercised when every line of it, one per dataset row, reached a Rust route', function () {
    $exercised = ExercisedTests::fromJsonl([
        __DIR__.'/../../Fixtures/Parity/Score/rust-exercised-1.jsonl',
        __DIR__.'/../../Fixtures/Parity/Score/rust-exercised-2.jsonl',
    ]);

    expect($exercised->covers('tests/Feature/AFeatureTest.php::group > it nests'))->toBeTrue()
        ->and($exercised->covers('tests/Browser/ABrowserTest.php::it renders in a browser'))->toBeTrue()
        ->and($exercised->covers('tests/Feature/AFeatureTest.php::it fails on Rust'))->toBeFalse()
        ->and($exercised->covers('tests/Feature/AFeatureTest.php::it has rows'))->toBeFalse()
        ->and($exercised->covers('tests/Feature/AFeatureTest.php::it is missing from the Rust run'))->toBeFalse();
});

it('names the line of a sidecar it cannot read, blank lines counted', function () {
    $path = tempnam(sys_get_temp_dir(), 'sidecar');
    file_put_contents($path, "{\"id\":\"a\",\"routes\":[]}\n\nnot json\n");

    try {
        ExercisedTests::fromJsonl([$path]);
    } finally {
        unlink($path);
    }
})->throws(InvalidScoreInputException::class, 'line 3: not a {"id", "routes"} record');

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
