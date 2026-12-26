<?php

use App\Services\Parity\JsonFile;
use Illuminate\Support\Facades\File;
use Symfony\Component\Console\Command\Command;

const PARITY_CLASSIFY_ROOT = 'storage/framework/testing/parity-classify';

/**
 * Writes a file into the scratch project the command scans through --root.
 */
function parityProjectFile(string $path, string $contents): void
{
    File::ensureDirectoryExists(dirname(base_path(PARITY_CLASSIFY_ROOT."/{$path}")));
    File::put(base_path(PARITY_CLASSIFY_ROOT."/{$path}"), $contents);
}

/**
 * @return list<array<string, mixed>>
 */
function parityClassification(): array
{
    return json_decode(File::get(base_path(PARITY_CLASSIFY_ROOT.'/parity/tests.json')), true);
}

beforeEach(function () {
    parityProjectFile('tests/Pest.php', <<<'PHP'
        <?php
        function visitAccounts() { return test()->get('/accounts'); }
        pest()->beforeEach(function () { config(['cache.limiter' => 'array']); })->in('Unit');
        pest()->extend(Tests\TestCase::class)->in('Feature');
        PHP);

    parityProjectFile('tests/Feature/AccountsTest.php', <<<'PHP'
        <?php
        it('lists accounts', function () { visitAccounts()->assertOk(); });
        describe('totals', function () {
            test('are computed', function () { expect(app(Totals::class)->sum())->toBe(0); });
        });
        PHP);

    parityProjectFile('tests/Unit/MoneyTest.php', <<<'PHP'
        <?php
        it('formats', fn () => expect(1)->toBe(1))->with([1, 2]);
        PHP);

    parityProjectFile('tests/Fixtures/IgnoredTest.php', "<?php\nit('is no test of any suite', fn () => null);\n");
});

afterEach(function () {
    File::deleteDirectory(base_path(PARITY_CLASSIFY_ROOT));
});

it('writes every test of every suite, sorted by ID, with its class and reasons', function () {
    $this->artisan('parity:classify', ['--root' => base_path(PARITY_CLASSIFY_ROOT)])
        ->expectsOutputToContain('Wrote 3 tests to parity/tests.json.')
        ->assertExitCode(Command::SUCCESS);

    expect(parityClassification())->toBe([
        [
            'id' => 'tests/Feature/AccountsTest.php::it lists accounts',
            'file' => 'tests/Feature/AccountsTest.php',
            'suite' => 'Feature',
            'class' => 'portable',
            'reasons' => [],
            'rust_port' => null,
        ],
        [
            'id' => 'tests/Feature/AccountsTest.php::totals > are computed',
            'file' => 'tests/Feature/AccountsTest.php',
            'suite' => 'Feature',
            'class' => 'in-process',
            'reasons' => ['no-http-call'],
            'rust_port' => null,
        ],
        [
            'id' => 'tests/Unit/MoneyTest.php::it formats',
            'file' => 'tests/Unit/MoneyTest.php',
            'suite' => 'Unit',
            'class' => 'in-process',
            'reasons' => ['needs-hook:config', 'unit-suite'],
            'rust_port' => null,
        ],
    ]);
});

it('writes to an absolute output path', function () {
    $output = base_path(PARITY_CLASSIFY_ROOT.'/elsewhere/tests.json');

    $this->artisan('parity:classify', ['--root' => base_path(PARITY_CLASSIFY_ROOT), '--output' => $output])
        ->assertExitCode(Command::SUCCESS);

    expect(json_decode(File::get($output), true))->toHaveCount(3);
});

it('checks without writing: passes when the file matches, fails when it is missing or stale', function () {
    $root = base_path(PARITY_CLASSIFY_ROOT);
    $output = $root.'/parity/tests.json';

    $this->artisan('parity:classify', ['--root' => $root, '--check' => true])
        ->expectsOutputToContain('parity/tests.json is out of date: run `php artisan parity:classify`')
        ->assertExitCode(Command::FAILURE);

    expect(File::exists($output))->toBeFalse();

    $this->artisan('parity:classify', ['--root' => $root])->assertExitCode(Command::SUCCESS);

    $this->artisan('parity:classify', ['--root' => $root, '--check' => true])
        ->expectsOutputToContain('The test classification is up to date.')
        ->assertExitCode(Command::SUCCESS);

    parityProjectFile('tests/Unit/NewTest.php', "<?php\nit('is new', fn () => expect(1)->toBe(1));\n");
    $written = File::get($output);

    $this->artisan('parity:classify', ['--root' => $root, '--check' => true])
        ->assertExitCode(Command::FAILURE);

    expect(File::get($output))->toBe($written);
});

it('prints a summary per suite and class', function () {
    $this->artisan('parity:classify', ['--root' => base_path(PARITY_CLASSIFY_ROOT)])
        ->expectsTable(['Suite', 'portable', 'in-process', 'total'], [
            ['Feature', 1, 1, 2],
            ['Unit', 0, 1, 1],
            ['Browser', 0, 0, 0],
            ['Performance', 0, 0, 0],
            ['Total', 1, 2, 3],
        ])
        ->assertExitCode(Command::SUCCESS);
});

it('applies manual overrides last and reports the ones that match no test', function () {
    parityProjectFile('parity/classification-overrides.json', json_encode([
        'tests/Feature/AccountsTest.php::totals > are computed' => ['class' => 'portable', 'reason' => 'the remote driver covers it'],
        'tests/Feature/AccountsTest.php::it was renamed' => ['class' => 'in-process', 'reason' => 'stale'],
    ]));

    $this->artisan('parity:classify', ['--root' => base_path(PARITY_CLASSIFY_ROOT)])
        ->expectsOutputToContain('Overrides matching no test')
        ->expectsOutputToContain('tests/Feature/AccountsTest.php::it was renamed')
        ->assertExitCode(Command::SUCCESS);

    expect(collect(parityClassification())->firstWhere('id', 'tests/Feature/AccountsTest.php::totals > are computed'))
        ->class->toBe('portable')
        ->reasons->toBe(['no-http-call', 'override: the remote driver covers it']);
});

it('records the Rust test an override names as the port of an in-process test', function () {
    parityProjectFile('parity/classification-overrides.json', json_encode([
        'tests/Unit/MoneyTest.php::it formats' => ['class' => 'in-process', 'reason' => 'ported', 'rust_port' => 'money::it_formats'],
    ]));

    $this->artisan('parity:classify', ['--root' => base_path(PARITY_CLASSIFY_ROOT)])->assertExitCode(Command::SUCCESS);

    $tests = collect(parityClassification());

    expect($tests->firstWhere('id', 'tests/Unit/MoneyTest.php::it formats'))
        ->class->toBe('in-process')
        ->rust_port->toBe('money::it_formats')
        ->and($tests->firstWhere('id', 'tests/Feature/AccountsTest.php::totals > are computed'))
        ->rust_port->toBeNull();
});

it('records the test an override names as covering an in-process test', function () {
    parityProjectFile('parity/classification-overrides.json', json_encode([
        'tests/Unit/MoneyTest.php::it formats' => ['class' => 'in-process', 'reason' => 'the cross-check formats random amounts', 'covered_by' => 'amounts_match_php'],
    ]));

    $this->artisan('parity:classify', ['--root' => base_path(PARITY_CLASSIFY_ROOT)])->assertExitCode(Command::SUCCESS);

    $tests = collect(parityClassification());

    expect($tests->firstWhere('id', 'tests/Unit/MoneyTest.php::it formats'))
        ->toMatchArray(['class' => 'in-process', 'rust_port' => null, 'covered_by' => 'amounts_match_php'])
        ->and($tests->firstWhere('id', 'tests/Feature/AccountsTest.php::totals > are computed'))
        ->not->toHaveKey('covered_by');
});

it('sorts the overrides by test ID, and --check fails until they are', function () {
    $formats = ['class' => 'in-process', 'reason' => 'money/é', 'rust_port' => 'money::it_formats'];
    $totals = ['class' => 'portable', 'reason' => 'the remote driver covers it'];
    $options = ['--root' => base_path(PARITY_CLASSIFY_ROOT)];
    $overrides = fn (): string => File::get(base_path(PARITY_CLASSIFY_ROOT.'/parity/classification-overrides.json'));

    parityProjectFile('parity/classification-overrides.json', $unsorted = JsonFile::encode([
        'tests/Unit/MoneyTest.php::it formats' => $formats,
        'tests/Feature/AccountsTest.php::totals > are computed' => $totals,
    ]));

    $this->artisan('parity:classify', $options + ['--check' => true])
        ->expectsOutputToContain('is not sorted by test ID')
        ->assertExitCode(Command::FAILURE);
    expect($overrides())->toBe($unsorted);

    $this->artisan('parity:classify', $options)->assertExitCode(Command::SUCCESS);
    expect($overrides())->toBe(JsonFile::encode([
        'tests/Feature/AccountsTest.php::totals > are computed' => $totals,
        'tests/Unit/MoneyTest.php::it formats' => $formats,
    ]));

    $this->artisan('parity:classify', $options + ['--check' => true])->assertExitCode(Command::SUCCESS);
});

it('refuses overrides that are not an object of valid classes and reasons', function (array $overrides, string $error) {
    parityProjectFile('parity/classification-overrides.json', json_encode($overrides));

    $this->artisan('parity:classify', ['--root' => base_path(PARITY_CLASSIFY_ROOT)])
        ->expectsOutputToContain($error)
        ->assertExitCode(Command::INVALID);

    expect(File::exists(base_path(PARITY_CLASSIFY_ROOT.'/parity/tests.json')))->toBeFalse();
})->with([
    'unknown class' => [['tests/Unit/MoneyTest.php::it formats' => ['class' => 'remote', 'reason' => 'x']], 'needs a class (portable|in-process) and a reason'],
    'missing reason' => [['tests/Unit/MoneyTest.php::it formats' => ['class' => 'portable']], 'needs a class (portable|in-process) and a reason'],
    'not an object' => [[['class' => 'portable', 'reason' => 'x']], 'is not a JSON object'],
    'empty rust port' => [['tests/Unit/MoneyTest.php::it formats' => ['class' => 'in-process', 'reason' => 'x', 'rust_port' => '']], 'names its rust_port as a Rust test name'],
    'empty covered_by' => [['tests/Unit/MoneyTest.php::it formats' => ['class' => 'in-process', 'reason' => 'x', 'covered_by' => '']], 'names in covered_by the test that covers it'],
    'covered_by next to a rust port' => [['tests/Unit/MoneyTest.php::it formats' => ['class' => 'in-process', 'reason' => 'x', 'rust_port' => 'a', 'covered_by' => 'b']], 'for in-process tests without a rust_port'],
    'covered_by moving a portable test in process' => [['tests/Feature/AccountsTest.php::it lists accounts' => ['class' => 'in-process', 'reason' => 'x', 'covered_by' => 'b']], 'the test is portable, so it has to pass against Rust itself'],
    'covered_by on a portable test' => [['tests/Unit/MoneyTest.php::it formats' => ['class' => 'portable', 'reason' => 'x', 'covered_by' => 'b']], 'for in-process tests without a rust_port'],
]);

it('warns about tests whose ID cannot be derived statically', function () {
    parityProjectFile('tests/Feature/DynamicTest.php', "<?php\nit(sprintf('is %s', 'dynamic'), fn () => null);\n");

    $this->artisan('parity:classify', ['--root' => base_path(PARITY_CLASSIFY_ROOT)])
        ->expectsOutputToContain('tests/Feature/DynamicTest.php:2')
        ->assertExitCode(Command::SUCCESS);
});
