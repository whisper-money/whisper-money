<?php

use App\Http\Controllers\AccountController;
use App\Http\Requests\Ai\PreviewRuleSuggestionRequest;
use App\Services\Parity\Coverage\CodeRegion;
use App\Services\Parity\Coverage\CoverageReport;
use App\Services\Parity\Inventory\InventoryItem;
use Illuminate\Support\Facades\File;
use Tests\Fixtures\Parity\Coverage\CoverageFile;
use Tests\Fixtures\Parity\Inventory\FixedInventoryGenerator;

const COVERAGE_COMMAND_SCRATCH = 'storage/framework/testing/parity-coverage-command';

const SHOW_TEST = 'tests/Feature/AccountControllerTest.php::accounts > it shows an account';

const OTHER_SHOW_TEST = 'tests/Feature/AccountShowTest.php::it shows the balance';

afterEach(function () {
    File::deleteDirectory(base_path(COVERAGE_COMMAND_SCRATCH));
});

/**
 * Lays out an inventory of three items, a test catalog and a coverage file in
 * which two tests run AccountController@show, no
 * test runs the form request's rules(), and one test is not in the catalog.
 *
 * @return array<string, string> the command's options
 */
function coverageFixture(): array
{
    $scratch = base_path(COVERAGE_COMMAND_SCRATCH);
    File::ensureDirectoryExists($scratch);

    FixedInventoryGenerator::bind([
        InventoryItem::make('route', 'GET /accounts/{account}', 'app/Http/Controllers/AccountController.php:1', ['action' => AccountController::class.'@show', 'schema' => new stdClass]),
        InventoryItem::make('form-request', PreviewRuleSuggestionRequest::class, 'app/Http/Requests/Ai/PreviewRuleSuggestionRequest.php:1'),
        InventoryItem::make('enum', 'App\Enums\AccountType', 'app/Enums/AccountType.php:1'),
    ]);
    File::put("{$scratch}/tests.json", json_encode([['id' => SHOW_TEST], ['id' => OTHER_SHOW_TEST]]));

    $show = new ReflectionMethod(AccountController::class, 'show');
    $line = (int) $show->getStartLine() + 2;

    // Relative to app/, as a run collecting app/ only writes it.
    CoverageFile::write("{$scratch}/coverage.php", base_path('app'), [
        'Http/Controllers/AccountController.php' => [$line => [
            'P\Tests\Feature\AccountControllerTest::__pest_evaluable__accounts__→_it_shows_an_account#(1)',
            'P\Tests\Feature\AccountShowTest::__pest_evaluable_it_shows_the_balance',
            'P\Tests\Feature\GoneTest::__pest_evaluable_it_was_deleted',
        ]],
        // Executable, but no test ran it.
        'Http/Requests/Ai/PreviewRuleSuggestionRequest.php' => [(new ReflectionMethod(PreviewRuleSuggestionRequest::class, 'rules'))->getStartLine() + 2 => []],
    ]);

    return [
        '--from' => COVERAGE_COMMAND_SCRATCH.'/coverage.php',
        '--coverage' => COVERAGE_COMMAND_SCRATCH.'/coverage.json',
        '--tests' => COVERAGE_COMMAND_SCRATCH.'/tests.json',
        '--gaps' => COVERAGE_COMMAND_SCRATCH.'/gaps.json',
    ];
}

test('records the tests covering each item in coverage.json, sorted by id', function () {
    $this->artisan('parity:coverage', coverageFixture())->assertSuccessful();

    $coverage = File::get(base_path(COVERAGE_COMMAND_SCRATCH.'/coverage.json'));

    expect(json_decode($coverage, true))->toBe([
        'enum:App\Enums\AccountType' => null,
        'form-request:'.PreviewRuleSuggestionRequest::class => [],
        'route:GET /accounts/{account}' => [SHOW_TEST, OTHER_SHOW_TEST],
    ])
        ->and($coverage)->toStartWith("{\n    \"enum:");
});

test('writes nothing and names the items whose code is gone', function () {
    $options = coverageFixture();
    FixedInventoryGenerator::bind([InventoryItem::make('job', 'App\Jobs\RemovedJob', 'app/Jobs/RemovedJob.php:1')]);

    $this->artisan('parity:coverage', $options)
        ->expectsOutputToContain('job:App\Jobs\RemovedJob')
        ->assertFailed();

    expect(File::exists(base_path($options['--coverage'])))->toBeFalse()
        ->and(File::exists(base_path($options['--gaps'])))->toBeFalse();
});

test('lists the tests it could not name when verbose', function () {
    $this->artisan('parity:coverage', [...coverageFixture(), '-v' => true])
        ->expectsOutputToContain('P\Tests\Feature\GoneTest::__pest_evaluable_it_was_deleted')
        ->assertSuccessful();
});

test('writes the uncovered items by kind to gaps.json and prints a summary', function () {
    $this->artisan('parity:coverage', coverageFixture())
        ->expectsTable(['Kind', 'Items', 'Covered', 'Gaps', 'N/A', 'Covered %'], [
            ['enum', 1, 0, 0, 1, '-'],
            ['form-request', 1, 0, 1, 0, '0 %'],
            ['route', 1, 1, 0, 0, '100 %'],
            ['total', 3, 1, 1, 1, '50 %'],
        ])
        ->expectsOutputToContain('1 tests in the coverage file have no ID')
        ->assertSuccessful();

    expect(json_decode(File::get(base_path(COVERAGE_COMMAND_SCRATCH.'/gaps.json')), true))
        ->toBe(['gaps' => ['form-request' => ['form-request:'.PreviewRuleSuggestionRequest::class]]]);
});

test('running it twice gives the same files', function () {
    $options = coverageFixture();

    $this->artisan('parity:coverage', $options)->assertSuccessful();
    $first = [File::get(base_path($options['--coverage'])), File::get(base_path($options['--gaps']))];

    $this->artisan('parity:coverage', $options)->assertSuccessful();

    expect([File::get(base_path($options['--coverage'])), File::get(base_path($options['--gaps']))])->toBe($first);
});

test('fails with a hint when there is no coverage file', function () {
    $this->artisan('parity:coverage', ['--from' => COVERAGE_COMMAND_SCRATCH.'/missing.php'])
        ->expectsOutputToContain('No coverage file')
        ->assertFailed();
});

test('the report reads files relative to the repository root, whatever the run reduced them to', function () {
    $report = CoverageReport::fromData(
        CoverageFile::data(['app/Foo.php' => [3 => ['a', 'b'], 4 => ['b', 'c'], 5 => []]]),
        '/repo',
        '/repo',
    );

    expect($report->measures(CodeRegion::span('app/Foo.php', 1, 3)))->toBeTrue()
        ->and($report->measures(CodeRegion::span('app/Foo.php', 1, 2)))->toBeFalse()
        ->and($report->measures(CodeRegion::span('app/Bar.php', 1, 9)))->toBeFalse()
        ->and($report->testsExecuting(CodeRegion::span('app/Foo.php', 4, 5)))->toBe(['b', 'c'])
        ->and($report->testsExecuting(CodeRegion::span('app/Foo.php', 1, 9)))->toBe(['a', 'b', 'c'])
        ->and($report->testsExecuting(CodeRegion::span('app/Bar.php', 1, 9)))->toBe([])
        ->and(CoverageReport::fromData(CoverageFile::data(['Foo.php' => [3 => ['a']]]), '/repo/app', '/repo')->measures(CodeRegion::span('app/Foo.php', 3, 3)))->toBeTrue();
});
