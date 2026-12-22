<?php

use App\Console\Commands\ParityProgressCommand;
use Illuminate\Console\Command;
use Illuminate\Support\Facades\File;

const PROGRESS_SCRATCH = 'storage/framework/testing/parity-progress';

const PROGRESS_FIXTURES = 'tests/Fixtures/Parity/Progress';

beforeEach(function () {
    File::ensureDirectoryExists(base_path(PROGRESS_SCRATCH));
    File::copy(base_path(PROGRESS_FIXTURES.'/README.md'), base_path(PROGRESS_SCRATCH.'/README.md'));
    File::copy(base_path(PROGRESS_FIXTURES.'/baseline.json'), base_path(PROGRESS_SCRATCH.'/baseline.json'));
});

afterEach(function () {
    File::deleteDirectory(base_path(PROGRESS_SCRATCH));
});

/**
 * The command's options: the fixtures, and a scratch README and baseline to change.
 *
 * @return array<string, mixed>
 */
function progressOptions(array $options = []): array
{
    return $options + [
        '--tests' => PROGRESS_FIXTURES.'/tests.json',
        '--inventory' => PROGRESS_FIXTURES.'/inventory.json',
        '--baseline' => PROGRESS_SCRATCH.'/baseline.json',
        '--scope' => PROGRESS_SCRATCH.'/out-of-scope.json',
        '--readme' => PROGRESS_SCRATCH.'/README.md',
    ];
}

function progressReadme(): string
{
    return File::get(base_path(PROGRESS_SCRATCH.'/README.md'));
}

test('writes the progress between the README markers, leaving the rest of the README alone', function () {
    $this->artisan('parity:progress', progressOptions())
        ->expectsOutputToContain('Rust migration 44.5 % complete')
        ->assertSuccessful();

    // Behaviour 2 of 4 tests (a baseline test the catalog lacks doesn't count), inventory
    // 3 done and 1 partial of 8 items, schema floor 20: 0.5 × 50 + 0.4 × 43.75 + 0.1 × 20.
    expect(progressReadme())->toBe(File::get(base_path(PROGRESS_FIXTURES.'/README.expected.md')));
});

test('gives the same README when run again', function () {
    $this->artisan('parity:progress', progressOptions())->assertSuccessful();
    $first = progressReadme();

    $this->artisan('parity:progress', progressOptions())->assertSuccessful();

    expect(progressReadme())->toBe($first);
});

test('--check passes on a current README', function () {
    $this->artisan('parity:progress', progressOptions())->assertSuccessful();

    $this->artisan('parity:progress', progressOptions(['--check' => true]))
        ->expectsOutputToContain('up to date')
        ->assertSuccessful();
});

test('--check fails on a stale README, and writes nothing', function () {
    $this->artisan('parity:progress', progressOptions(['--check' => true]))
        ->expectsOutputToContain('run `php artisan parity:progress` and commit README.md')
        ->assertFailed();

    expect(progressReadme())->toBe(File::get(base_path(PROGRESS_FIXTURES.'/README.md')));
});

test('--check fails once the baseline grows', function () {
    $this->artisan('parity:progress', progressOptions())->assertSuccessful();

    $baseline = json_decode(File::get(base_path(PROGRESS_SCRATCH.'/baseline.json')), true);
    $baseline['tests'][] = 'tests/Feature/AFeatureTest.php::it does not yet';
    File::put(base_path(PROGRESS_SCRATCH.'/baseline.json'), json_encode($baseline));

    $this->artisan('parity:progress', progressOptions(['--check' => true]))->assertFailed();
});

test('leaves out what is out of scope, and tells apart the tests another one covers', function () {
    $tests = json_decode(File::get(base_path(PROGRESS_FIXTURES.'/tests.json')), true);
    $tests[3]['covered_by'] = 'tests::amounts_match_php';
    File::put(base_path(PROGRESS_SCRATCH.'/tests.json'), json_encode($tests));
    File::put(base_path(PROGRESS_SCRATCH.'/baseline.json'), json_encode(['schema_floor' => 20, 'tests' => array_column([$tests[0], $tests[2], $tests[3]], 'id')]));
    File::put(base_path(PROGRESS_SCRATCH.'/out-of-scope.json'), json_encode([
        'tests' => ['tests/Feature/AFeatureTest.php::it does not yet' => 'one-off'],
        'inventory' => ['command:demo:run' => 'one-off'],
    ]));

    $this->artisan('parity:progress', progressOptions(['--tests' => PROGRESS_SCRATCH.'/tests.json']))->assertSuccessful();

    expect(progressReadme())
        ->toContain('3 of the 3 tests in scope (`parity/tests.json`) are in the baseline: 1 pass against Rust, 1 are ported to `cargo test`, 1 are covered by a cross-check or another test')
        ->toContain('of the 7 items in scope')
        ->toContain('| Out of scope | not counted | 1 tests and 1 inventory items');
});

test('refuses a README without its markers', function (string $readme) {
    File::put(base_path(PROGRESS_SCRATCH.'/README.md'), $readme);

    $this->artisan('parity:progress', progressOptions())
        ->expectsOutputToContain('around the progress block')
        ->assertExitCode(Command::INVALID);

    expect(progressReadme())->toBe($readme);
})->with([
    'no markers' => "# A project\n",
    'no end marker' => "<!-- parity-progress:start -->\n",
    'markers swapped' => "<!-- parity-progress:end -->\n<!-- parity-progress:start -->\n",
    'two blocks' => str_repeat("<!-- parity-progress:start -->\n<!-- parity-progress:end -->\n", 2),
]);

test('refuses a missing or malformed input', function (string $option, string $path) {
    $this->artisan('parity:progress', progressOptions([$option => $path]))->assertExitCode(Command::INVALID);

    expect(progressReadme())->toBe(File::get(base_path(PROGRESS_FIXTURES.'/README.md')));
})->with([
    'no catalog' => ['--tests', PROGRESS_FIXTURES.'/missing.json'],
    'an inventory without items' => ['--inventory', PROGRESS_FIXTURES.'/tests.json'],
    'no README' => ['--readme', PROGRESS_SCRATCH.'/missing.md'],
]);

test('ignores a marker quoted inside a line', function () {
    $readme = "Put the block between `<!-- parity-progress:start -->` and `<!-- parity-progress:end -->`.\n\n"
        .File::get(base_path(PROGRESS_FIXTURES.'/README.md'));
    File::put(base_path(PROGRESS_SCRATCH.'/README.md'), $readme);

    $this->artisan('parity:progress', progressOptions())->assertSuccessful();

    expect(progressReadme())->toStartWith('Put the block between `<!-- parity-progress:start -->`')
        ->toContain('44.5 % complete');
});

test('the other parity commands refresh the progress only when they work on the committed files', function (array $paths, bool $refreshes) {
    $command = Mockery::mock(Command::class);
    $command->shouldReceive('call')->with('parity:progress')->times($refreshes ? 1 : 0)->andReturn(Command::FAILURE);

    // The refresh's exit code is theirs, so a README it can't write fails them too.
    expect(ParityProgressCommand::refreshFrom($command, $paths))->toBe($refreshes ? Command::FAILURE : Command::SUCCESS);
})->with([
    'the committed inventory' => [['inventory' => 'parity/inventory.json'], true],
    'the committed inventory, spelled otherwise' => [['inventory' => './parity/../parity/inventory.json'], true],
    'the committed catalog, by absolute path' => [['tests' => dirname(__DIR__, 4).'/parity/tests.json'], true],
    'the committed catalog, inventory and baseline' => [['tests' => 'parity/tests.json', 'inventory' => 'parity/inventory.json', 'baseline' => 'parity/baseline.json'], true],
    'a scratch inventory' => [['inventory' => 'storage/framework/testing/inventory.json'], false],
    'a scratch baseline' => [['baseline' => '/tmp/baseline.json', 'tests' => 'parity/tests.json'], false],
]);
