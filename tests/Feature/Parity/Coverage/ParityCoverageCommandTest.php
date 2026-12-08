<?php

use App\Http\Controllers\AccountController;
use App\Http\Requests\Ai\PreviewRuleSuggestionRequest;
use App\Services\Parity\Coverage\CodeRegion;
use App\Services\Parity\Coverage\CoverageReport;
use App\Services\Parity\Inventory\InventoryGenerator;
use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\InventoryRepository;
use Illuminate\Support\Facades\File;
use Tests\Fixtures\Parity\Coverage\CoverageFile;

const COVERAGE_COMMAND_SCRATCH = 'storage/framework/testing/parity-coverage-command';

const SHOW_TEST = 'tests/Feature/AccountControllerTest.php::accounts > it shows an account';

const OTHER_SHOW_TEST = 'tests/Feature/AccountShowTest.php::it shows the balance';

afterEach(function () {
    File::deleteDirectory(base_path(COVERAGE_COMMAND_SCRATCH));
});

/**
 * Makes the inventory generator return $items instead of the app's.
 *
 * @param  list<InventoryItem>  $items
 */
function fakeInventory(array $items): void
{
    app()->instance(InventoryGenerator::class, new class($items) extends InventoryGenerator
    {
        /** @param list<InventoryItem> $items */
        public function __construct(private array $items) {}

        public function generate(?array $collectors = null): array
        {
            return $this->items;
        }
    });
}

/**
 * Lays out an inventory of three items (one marked done in Rust), a test
 * catalog and a coverage file in which two tests run AccountController@show, no
 * test runs the form request's rules(), and one test is not in the catalog.
 *
 * @return array<string, string> the command's options
 */
function coverageFixture(): array
{
    $scratch = base_path(COVERAGE_COMMAND_SCRATCH);
    File::ensureDirectoryExists($scratch);

    fakeInventory([
        InventoryItem::make('route', 'GET /accounts/{account}', 'app/Http/Controllers/AccountController.php:1', ['action' => AccountController::class.'@show', 'schema' => new stdClass]),
        InventoryItem::make('form-request', PreviewRuleSuggestionRequest::class, 'app/Http/Requests/Ai/PreviewRuleSuggestionRequest.php:1'),
        InventoryItem::make('enum', 'App\Enums\AccountType', 'app/Enums/AccountType.php:1'),
    ]);
    File::put("{$scratch}/inventory.json", json_encode(['items' => [['id' => 'route:GET /accounts/{account}', 'notes' => 'a field another step added']]]));
    File::ensureDirectoryExists("{$scratch}/rust");
    File::put("{$scratch}/rust/accounts.rs", "// @parity route:GET /accounts/{account} done\npub async fn show() {}\n");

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
        '--inventory' => COVERAGE_COMMAND_SCRATCH.'/inventory.json',
        '--tests' => COVERAGE_COMMAND_SCRATCH.'/tests.json',
        '--gaps' => COVERAGE_COMMAND_SCRATCH.'/gaps.json',
        '--rust' => COVERAGE_COMMAND_SCRATCH.'/rust',
    ];
}

test('records the tests covering each item, with the Rust statuses and what other steps recorded', function () {
    $this->artisan('parity:coverage', coverageFixture())->assertSuccessful();

    $items = app(InventoryRepository::class)->read(base_path(COVERAGE_COMMAND_SCRATCH.'/inventory.json'));

    expect($items['route:GET /accounts/{account}']['covered_by'])->toBe([SHOW_TEST, OTHER_SHOW_TEST])
        ->and($items['route:GET /accounts/{account}']['rust_status'])->toBe('done')
        ->and($items['route:GET /accounts/{account}']['notes'])->toBe('a field another step added')
        ->and($items['form-request:'.PreviewRuleSuggestionRequest::class]['covered_by'])->toBe([])
        ->and($items['enum:App\Enums\AccountType']['covered_by'])->toBeNull()
        ->and(File::get(base_path(COVERAGE_COMMAND_SCRATCH.'/inventory.json')))->toContain('"schema": {}');
});

test('writes nothing and names the items whose code is gone', function () {
    $options = coverageFixture();
    fakeInventory([InventoryItem::make('job', 'App\Jobs\RemovedJob', 'app/Jobs/RemovedJob.php:1')]);
    File::delete(base_path($options['--rust'].'/accounts.rs'));
    $before = File::get(base_path($options['--inventory']));

    $this->artisan('parity:coverage', $options)
        ->expectsOutputToContain('job:App\Jobs\RemovedJob')
        ->assertFailed();

    expect(File::get(base_path($options['--inventory'])))->toBe($before)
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
    $first = [File::get(base_path($options['--inventory'])), File::get(base_path($options['--gaps']))];

    $this->artisan('parity:coverage', $options)->assertSuccessful();

    expect([File::get(base_path($options['--inventory'])), File::get(base_path($options['--gaps']))])->toBe($first);
});

test('writes nothing when the Rust markers are not valid', function () {
    $options = coverageFixture();
    File::put(base_path($options['--rust'].'/accounts.rs'), "// @parity route:GET /nowhere done\n");

    $this->artisan('parity:coverage', $options)
        ->expectsOutputToContain('Rust parity markers are not valid')
        ->assertFailed();

    expect(File::exists(base_path($options['--gaps'])))->toBeFalse();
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
