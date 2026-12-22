<?php

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Score\ScorecardMarkdown;
use App\Services\Parity\Score\Waivers;
use Illuminate\Support\Facades\File;
use Tests\Fixtures\Parity\Inventory\FixedInventoryGenerator;

const SCORE_SCRATCH = 'storage/framework/testing/parity-score';

const SCORE_FIXTURES = 'tests/Fixtures/Parity/Score';

const SCORE_NESTS = 'tests/Feature/AFeatureTest.php::group > it nests';

const SCORE_FAILS_ON_PHP = 'tests/Feature/AFeatureTest.php::it fails on PHP';

const SCORE_FAILS_ON_RUST = 'tests/Feature/AFeatureTest.php::it fails on Rust';

const SCORE_MISSING_FROM_RUST = 'tests/Feature/AFeatureTest.php::it is missing from the Rust run';

const SCORE_WAIVED = 'tests/Feature/AFeatureTest.php::it is waived';

const SCORE_PASSES_EVERYWHERE = 'tests/Feature/AFeatureTest.php::it passes everywhere';

const SCORE_BROWSER = 'tests/Browser/ABrowserTest.php::it renders in a browser';

const SCORE_PORTED = 'tests/Unit/AUnitTest.php::it is ported';

const SCORE_NOT_PORTED = 'tests/Unit/AUnitTest.php::it is not ported';

afterEach(function () {
    File::deleteDirectory(base_path(SCORE_SCRATCH));
});

/**
 * Lays out a fresh inventory of four items (one done and one partial in Rust),
 * a baseline of five tests and two waivers, next to the static fixtures: a
 * catalog of eleven tests, PHP and Rust JUnit reports (two shards each side),
 * the rust-mode sidecars (every test passing against Rust reached a Rust route),
 * `cargo test` output, coverage, gaps and a schema diff 25 % identical.
 *
 * @param  array<string, mixed>  $baseline
 * @param  array<string, string>  $waivers
 * @return array<string, mixed> the command's options
 */
function scoreFixture(array $baseline = [], array $waivers = []): array
{
    $scratch = base_path(SCORE_SCRATCH);
    File::ensureDirectoryExists($scratch);

    FixedInventoryGenerator::bind([
        InventoryItem::make('route', 'GET /fixture-a', 'app/Http/Controllers/Settings/FixtureController.php:10'),
        InventoryItem::make('route', 'GET /fixture-b', 'app/Http/Controllers/FixtureController.php:5'),
        InventoryItem::make('job', 'App\Jobs\FixtureJob', 'app/Jobs/FixtureJob.php:3'),
        InventoryItem::make('command', 'demo:run', 'routes/console.php:4'),
    ]);
    test()->artisan('parity:inventory', ['--output' => SCORE_SCRATCH.'/inventory.json', '--rust' => SCORE_FIXTURES.'/rust'])->assertSuccessful();

    File::put("{$scratch}/baseline.json", json_encode($baseline + [
        'schema_floor' => 20.0,
        'tests' => [SCORE_NESTS, SCORE_FAILS_ON_RUST, SCORE_MISSING_FROM_RUST, SCORE_WAIVED, SCORE_PASSES_EVERYWHERE],
    ]));
    File::put("{$scratch}/waivers.json", json_encode($waivers + [SCORE_WAIVED => 'the Rust side needs a hook', SCORE_NESTS => 'flaky']));

    return [
        '--php-junit' => [SCORE_FIXTURES.'/php-junit*.xml'],
        '--rust-junit' => [SCORE_FIXTURES.'/rust-junit-1.xml', SCORE_FIXTURES.'/rust-junit-2.xml'],
        '--cargo' => [SCORE_FIXTURES.'/cargo-test.txt'],
        '--rust-exercised' => [SCORE_FIXTURES.'/rust-exercised-[0-9].jsonl'],
        '--tests' => SCORE_FIXTURES.'/tests.json',
        '--inventory' => SCORE_SCRATCH.'/inventory.json',
        '--coverage' => SCORE_FIXTURES.'/coverage.json',
        '--gaps' => SCORE_FIXTURES.'/gaps.json',
        '--schema' => SCORE_FIXTURES.'/schema-diff.json',
        '--baseline' => SCORE_SCRATCH.'/baseline.json',
        '--waivers' => SCORE_SCRATCH.'/waivers.json',
        '--scope' => SCORE_SCRATCH.'/out-of-scope.json',
        '--json' => SCORE_SCRATCH.'/scorecard.json',
        '--markdown' => SCORE_SCRATCH.'/SCORECARD.md',
        '--rust' => SCORE_FIXTURES.'/rust',
    ];
}

/**
 * @return array<string, mixed>
 */
function scorecard(): array
{
    return json_decode(File::get(base_path(SCORE_SCRATCH.'/scorecard.json')), true);
}

function scorecardMarkdown(): string
{
    return File::get(base_path(SCORE_SCRATCH.'/SCORECARD.md'));
}

test('behaviour parity counts the tests passing against Rust among those passing on PHP, by suite', function () {
    $this->artisan('parity:score', scoreFixture())->assertSuccessful();

    // Passing on PHP: ten of eleven. Against Rust: the portable tests passing in every row
    // and shard, and the in-process test whose port passes in `cargo test`.
    expect(scorecard()['behaviour'])->toBe([
        'percent' => 40,
        'passing' => 4,
        'php_passing' => 10,
        'by_proof' => ['portable' => 3, 'ported' => 1, 'covered_by' => 0],
        'by_suite' => [
            ['suite' => 'Browser', 'php_passing' => 1, 'passing' => 1, 'percent' => 100],
            ['suite' => 'Feature', 'php_passing' => 6, 'passing' => 2, 'percent' => 33.3],
            ['suite' => 'Unit', 'php_passing' => 3, 'passing' => 1, 'percent' => 33.3],
        ],
    ]);
});

test('the inventory counts done items and half the partial ones, by kind and by domain', function () {
    $this->artisan('parity:score', scoreFixture())->assertSuccessful();

    $inventory = scorecard()['inventory'];

    expect(array_diff_key($inventory, array_flip(['by_kind', 'by_domain'])))->toBe(['percent' => 37.5, 'items' => 4, 'done' => 1, 'partial' => 1, 'missing' => 2])
        ->and(array_column($inventory['by_kind'], 'percent', 'kind'))->toBe(['command' => 0, 'job' => 0, 'route' => 75])
        ->and(array_column($inventory['by_domain'], 'percent', 'domain'))->toBe([
            'Http/Controllers' => 50,
            'Http/Controllers/Settings' => 100,
            'Jobs' => 0,
            'routes' => 0,
        ]);
});

test('reports the schema against its floor, the coverage and the gaps', function () {
    $this->artisan('parity:score', scoreFixture())->assertSuccessful();

    expect(scorecard()['schema'])->toBe(['percent' => 25, 'floor' => 20, 'tables' => 4, 'identical' => 1])
        ->and(scorecard()['coverage'])->toBe([
            'percent' => 66.7, 'items' => 4, 'covered' => 2, 'not_applicable' => 1, 'gaps' => 1, 'gaps_by_kind' => ['route' => 1],
        ]);
});

test('regressions are the baseline tests not passing against Rust, a test missing from the run included, unless waived', function () {
    $this->artisan('parity:score', scoreFixture())->assertSuccessful();

    expect(scorecard()['baseline'])->toBe([
        'tests' => 5,
        'regressions' => [SCORE_FAILS_ON_RUST, SCORE_MISSING_FROM_RUST],
        // Passing against Rust but failing on PHP, the oracle: not a candidate for the baseline.
        'newly_passing' => [SCORE_BROWSER, SCORE_PORTED],
        'waived' => [SCORE_NESTS => 'flaky', SCORE_WAIVED => 'the Rust side needs a hook'],
        'stale_waivers' => [SCORE_NESTS],
    ]);
});

test('lists apart the tests failing on PHP, the in-process ones without a port and the ones the catalog lacks', function () {
    $this->artisan('parity:score', scoreFixture())->assertSuccessful();

    expect(scorecard())->toMatchArray([
        'php_failures' => [SCORE_FAILS_ON_PHP],
        'not_run_on_php' => 0,
        'in_process_without_port' => ['count' => 1, 'by_file' => ['tests/Unit/AUnitTest.php' => 1]],
        'unknown_tests' => ['tests/Feature/GoneTest.php::it was removed'],
    ]);
});

test('reads cargo test results in libtest JSON too', function () {
    $this->artisan('parity:score', [...scoreFixture(), '--cargo' => [SCORE_FIXTURES.'/cargo-test.json']])->assertSuccessful();

    expect(scorecard()['behaviour']['passing'])->toBe(4);
});

test('an in-process test only counts when its port passes in cargo test', function () {
    $this->artisan('parity:score', [...scoreFixture(), '--cargo' => [SCORE_FIXTURES.'/cargo-test-empty.txt']])->assertSuccessful();

    expect(scorecard()['behaviour']['passing'])->toBe(3)
        ->and(scorecard()['baseline']['newly_passing'])->not->toContain(SCORE_PORTED);
});

test('writes a Markdown scorecard for a PR comment', function () {
    $this->artisan('parity:score', scoreFixture())->assertSuccessful();

    expect(scorecardMarkdown())
        ->toStartWith(ScorecardMarkdown::MARKER."\n## Parity scorecard")
        ->toContain('| Behaviour parity | **40.0 %** | 4 of 10 tests passing on PHP pass against Rust |')
        ->toContain('| Inventory | **37.5 %** | 1 done and 1 partial of 4 items |')
        ->toContain('| Schema | **25.0 %** | 1 of 4 tables identical (floor 20.0 %) |')
        ->toContain('### :x: Regressions (2)')
        ->toContain('- `'.SCORE_MISSING_FROM_RUST.'`')
        ->toContain('### :tada: Newly passing (2)')
        ->toContain('| Http/Controllers/Settings | 1 | 1 | 0 | 100.0 % |')
        ->toContain('| route | 1 |')
        ->toContain('- `'.SCORE_WAIVED.'`: the Rust side needs a hook')
        ->toContain('Waivers no longer needed')
        ->toContain('Tests failing on PHP itself (fix them on `main`): 1')
        ->toContain('| `tests/Unit/AUnitTest.php` | 1 |')
        ->toContain('`tests/Feature/GoneTest.php::it was removed`');
});

test('the same inputs give the same files', function () {
    $options = scoreFixture();

    $this->artisan('parity:score', $options)->assertSuccessful();
    $first = [File::get(base_path($options['--json'])), scorecardMarkdown()];

    $this->artisan('parity:score', $options)->assertSuccessful();

    expect([File::get(base_path($options['--json'])), scorecardMarkdown()])->toBe($first);
});

test('--check fails on regressions and says which', function () {
    $this->artisan('parity:score', [...scoreFixture(), '--check' => true])
        ->expectsOutputToContain('2 baseline tests no longer pass against Rust')
        ->expectsOutputToContain(SCORE_MISSING_FROM_RUST)
        ->assertFailed();

    expect(File::exists(base_path(SCORE_SCRATCH.'/SCORECARD.md')))->toBeTrue();
});

test('--check passes when every failing baseline test is waived', function () {
    $options = scoreFixture(waivers: [SCORE_FAILS_ON_RUST => 'blocked on OAuth', SCORE_MISSING_FROM_RUST => 'moved to the browser suite']);

    $this->artisan('parity:score', [...$options, '--check' => true])
        ->expectsOutputToContain('The parity check passes')
        ->assertSuccessful();

    expect(scorecardMarkdown())->toContain('blocked on OAuth')->not->toContain('Regressions');
});

test('--check fails when the schema drops below the floor', function () {
    $options = scoreFixture(['schema_floor' => 50.0], [SCORE_FAILS_ON_RUST => 'reason', SCORE_MISSING_FROM_RUST => 'reason']);

    $this->artisan('parity:score', [...$options, '--check' => true])
        ->expectsOutputToContain('The schema is 25 % identical, below the floor of 50 %')
        ->assertFailed();
});

test('--check fails when the inventory is stale', function () {
    $options = scoreFixture(waivers: [SCORE_FAILS_ON_RUST => 'reason', SCORE_MISSING_FROM_RUST => 'reason']);
    $options['--rust'] = SCORE_SCRATCH.'/no-markers';
    File::ensureDirectoryExists(base_path($options['--rust']));

    $this->artisan('parity:score', [...$options, '--check' => true])
        ->expectsOutputToContain('The inventory is out of date')
        ->assertFailed();
});

test('--update-baseline adds the tests passing against Rust and on PHP, keeps the failing ones and raises the schema floor', function () {
    $options = scoreFixture(['schema_floor' => 10.0]);

    $this->artisan('parity:score', [...$options, '--update-baseline' => true])
        ->expectsOutputToContain('Added 2 tests')
        ->assertSuccessful();

    expect(json_decode(File::get(base_path($options['--baseline'])), true))->toBe([
        'schema_floor' => 25,
        'tests' => [SCORE_BROWSER, SCORE_NESTS, SCORE_FAILS_ON_RUST, SCORE_MISSING_FROM_RUST, SCORE_WAIVED, SCORE_PASSES_EVERYWHERE, SCORE_PORTED],
    ])
        ->and(scorecard()['baseline']['newly_passing'])->toBe([])
        ->and(scorecard()['baseline']['regressions'])->toBe([SCORE_FAILS_ON_RUST, SCORE_MISSING_FROM_RUST]);
});

test('--update-baseline never lowers the schema floor', function () {
    $options = scoreFixture(['schema_floor' => 30.0]);

    $this->artisan('parity:score', [...$options, '--update-baseline' => true])->assertSuccessful();

    expect(json_decode(File::get(base_path($options['--baseline'])), true)['schema_floor'])->toEqual(30);
});

test('a missing baseline and waivers file mean an empty baseline and no waivers', function () {
    $options = scoreFixture();
    File::delete([base_path($options['--baseline']), base_path($options['--waivers'])]);

    $this->artisan('parity:score', [...$options, '--check' => true])->assertSuccessful();

    expect(scorecard()['baseline'])->toMatchArray(['tests' => 0, 'regressions' => [], 'waived' => []]);
});

test('refuses inputs it cannot read, writing nothing', function (array $override, string $message) {
    $this->artisan('parity:score', [...scoreFixture(), ...$override])
        ->expectsOutputToContain($message)
        ->assertExitCode(2);

    expect(File::exists(base_path(SCORE_SCRATCH.'/scorecard.json')))->toBeFalse();
})->with([
    'no PHP report' => [['--php-junit' => [SCORE_SCRATCH.'/none-*.xml']], '--php-junit: no file matches'],
    'no rust-mode sidecar' => [['--rust-exercised' => [SCORE_SCRATCH.'/none-*.jsonl']], '--rust-exercised: no file matches'],
    'a sidecar that is not one' => [['--rust-exercised' => [SCORE_FIXTURES.'/tests.json']], 'not a {"id", "routes"} record'],
    'a report that is not XML' => [['--rust-junit' => [SCORE_FIXTURES.'/tests.json']], 'is not a readable JUnit report'],
    'no catalog' => [['--tests' => SCORE_SCRATCH.'/missing.json'], 'missing.json does not exist'],
    'a schema diff without summary' => [['--schema' => SCORE_FIXTURES.'/gaps.json'], 'it has no `summary`'],
]);

test('refuses a waiver without a reason and a malformed baseline', function (string $file, string $contents, string $message) {
    $options = scoreFixture();
    File::put(base_path(SCORE_SCRATCH."/{$file}"), $contents);

    $this->artisan('parity:score', $options)
        ->expectsOutputToContain($message)
        ->assertExitCode(2);
})->with([
    'waiver without reason' => ['waivers.json', '{"'.addslashes(SCORE_WAIVED).'": ""}', 'each with a reason'],
    'waivers as a list' => ['waivers.json', '["a"]', 'must be a JSON object'],
    'baseline without floor' => ['baseline.json', '{"tests": []}', 'is not a baseline'],
    'baseline without tests' => ['baseline.json', '{"schema_floor": 50}', 'is not a baseline'],
    'baseline with a test that is not an ID' => ['baseline.json', '{"schema_floor": 0, "tests": [1]}', 'is not a baseline'],
]);

test('cuts long lists in the Markdown, which the JSON keeps whole', function () {
    $gone = array_map(fn (int $n): string => "tests/Feature/GoneTest.php::it was test {$n}", range(1, 60));
    $options = scoreFixture(['tests' => [...$gone, SCORE_FAILS_ON_RUST, SCORE_MISSING_FROM_RUST]]);

    $this->artisan('parity:score', $options)->assertSuccessful();

    expect(scorecard()['baseline']['regressions'])->toHaveCount(62)
        ->and(scorecardMarkdown())->toContain('### :x: Regressions (62)')->toContain('- …and 12 more (see `parity/scorecard.json`).');
});

test('refuses --check together with --update-baseline, which would always pass', function () {
    $this->artisan('parity:score', [...scoreFixture(), '--check' => true, '--update-baseline' => true])
        ->expectsOutputToContain("don't go together")
        ->assertExitCode(2);
});

/**
 * The fixture, with a sidecar where only `it nests` reached a Rust route: `it passes
 * everywhere` (a baseline test), `it fails on PHP` and the browser test pass against Rust
 * without doing so.
 *
 * @return array<string, mixed>
 */
function vacuousFixture(): array
{
    return [...scoreFixture(), '--rust-exercised' => [SCORE_FIXTURES.'/rust-exercised-vacuous.jsonl']];
}

describe('vacuous tests', function () {
    test('a test passing against Rust without reaching a Rust route is vacuous, and does not count', function () {
        $this->artisan('parity:score', vacuousFixture())->assertSuccessful();

        expect(scorecard()['vacuous'])->toBe([
            'count' => 3,
            'by_file' => ['tests/Browser/ABrowserTest.php' => 1, 'tests/Feature/AFeatureTest.php' => 2],
            'tests' => [SCORE_BROWSER, SCORE_FAILS_ON_PHP, SCORE_PASSES_EVERYWHERE],
        ])
            ->and(scorecard()['behaviour'])->toMatchArray(['percent' => 20, 'passing' => 2])
            ->and(scorecard()['baseline'])->toMatchArray([
                'regressions' => [SCORE_FAILS_ON_RUST, SCORE_MISSING_FROM_RUST, SCORE_PASSES_EVERYWHERE],
                'newly_passing' => [SCORE_PORTED],
            ])
            ->and(scorecardMarkdown())
            ->toContain('| Vacuous | 3 tests | pass against Rust without reaching a Rust route: not counted |')
            ->toContain('<details><summary>Vacuous tests: passing against Rust without reaching a Rust route (3)</summary>')
            ->toContain('| `tests/Feature/AFeatureTest.php` | 2 |')
            ->toContain('<details><summary>Vacuous tests: 3</summary>')
            ->toContain('- `'.SCORE_PASSES_EVERYWHERE.'` (vacuous)')
            ->toContain('- `'.SCORE_FAILS_ON_RUST.'`'."\n");
    });

    test('a test with no line in the sidecar is vacuous too, and an in-process one never is', function () {
        $this->artisan('parity:score', [...scoreFixture(), '--rust-exercised' => [SCORE_FIXTURES.'/rust-exercised-1.jsonl']])->assertSuccessful();

        expect(scorecard()['vacuous']['tests'])->toBe([SCORE_BROWSER, SCORE_PASSES_EVERYWHERE])
            ->and(scorecard()['behaviour']['by_suite'][2])->toMatchArray(['suite' => 'Unit', 'passing' => 1]);
    });

    test('--check fails when a baseline test turns out vacuous', function () {
        $options = [
            ...scoreFixture(waivers: [SCORE_FAILS_ON_RUST => 'reason', SCORE_MISSING_FROM_RUST => 'reason']),
            '--rust-exercised' => [SCORE_FIXTURES.'/rust-exercised-vacuous.jsonl'],
        ];

        $this->artisan('parity:score', [...$options, '--check' => true])
            ->expectsOutputToContain('1 baseline tests no longer pass against Rust')
            ->expectsOutputToContain(SCORE_PASSES_EVERYWHERE.' (vacuous: passed without reaching a Rust route)')
            ->assertFailed();
    });

    test('--update-baseline never adds a vacuous test', function () {
        $options = vacuousFixture();

        $this->artisan('parity:score', [...$options, '--update-baseline' => true])
            ->expectsOutputToContain('Added 1 tests')
            ->assertSuccessful();

        expect(json_decode(File::get(base_path($options['--baseline'])), true)['tests'])
            ->not->toContain(SCORE_BROWSER)
            ->toContain(SCORE_PORTED, SCORE_PASSES_EVERYWHERE);
    });

    test('--prune-vacuous removes the vacuous baseline tests and waives them, so the removal passes the CI guard', function () {
        $options = vacuousFixture();

        $this->artisan('parity:score', [...$options, '--update-baseline' => true, '--prune-vacuous' => true])
            ->expectsOutputToContain('Removed 1 vacuous tests')
            ->assertSuccessful();

        expect(json_decode(File::get(base_path($options['--baseline'])), true)['tests'])
            ->toBe([SCORE_NESTS, SCORE_FAILS_ON_RUST, SCORE_MISSING_FROM_RUST, SCORE_WAIVED, SCORE_PORTED])
            ->and(json_decode(File::get(base_path($options['--waivers'])), true))->toBe([
                SCORE_NESTS => 'flaky',
                SCORE_WAIVED => 'the Rust side needs a hook',
                SCORE_PASSES_EVERYWHERE => Waivers::VACUOUS,
            ])
            ->and(scorecard()['baseline']['regressions'])->toBe([SCORE_FAILS_ON_RUST, SCORE_MISSING_FROM_RUST]);
    });

    test('--prune-vacuous only goes with --update-baseline', function () {
        $this->artisan('parity:score', [...vacuousFixture(), '--prune-vacuous' => true])
            ->expectsOutputToContain('only goes with --update-baseline')
            ->assertExitCode(2);
    });
});

/**
 * The fixture, with the test nothing replaces in Rust naming the one that covers it.
 *
 * @return array<string, mixed>
 */
function coveredByFixture(string $coveredBy): array
{
    $options = scoreFixture();
    $tests = array_map(
        fn (array $test): array => $test['id'] === SCORE_NOT_PORTED ? [...$test, 'covered_by' => $coveredBy] : $test,
        json_decode(File::get(base_path($options['--tests'])), true),
    );
    File::put(base_path(SCORE_SCRATCH.'/tests.json'), json_encode($tests));

    return [...$options, '--tests' => SCORE_SCRATCH.'/tests.json'];
}

describe('covered_by', function () {
    test('an in-process test counts, apart from the ported ones, when the test it names passes', function (string $coveredBy) {
        $this->artisan('parity:score', coveredByFixture($coveredBy))->assertSuccessful();

        expect(scorecard()['behaviour'])->toMatchArray(['passing' => 5, 'by_proof' => ['portable' => 3, 'ported' => 1, 'covered_by' => 1]])
            ->and(scorecard()['baseline']['newly_passing'])->toContain(SCORE_NOT_PORTED)
            ->and(scorecard()['in_process_without_port']['count'])->toBe(0)
            ->and(scorecardMarkdown())->toContain('| – covered by a cross-check | 1 tests |')->toContain('| – ported | 1 tests |');
    })->with([
        'a Rust test' => 'money::tests::it_formats',
        'a portable test' => SCORE_PASSES_EVERYWHERE,
    ]);

    test('it does not count when the test it names is gone, failed or was skipped', function (string $coveredBy) {
        $this->artisan('parity:score', coveredByFixture($coveredBy))->assertSuccessful();

        expect(scorecard()['behaviour'])->toMatchArray(['passing' => 4, 'by_proof' => ['portable' => 3, 'ported' => 1, 'covered_by' => 0]])
            ->and(scorecard()['baseline']['newly_passing'])->not->toContain(SCORE_NOT_PORTED)
            ->and(scorecard()['failing_proofs'])->toMatchArray([SCORE_NOT_PORTED => $coveredBy])
            ->and(scorecardMarkdown())->toContain('- `'.SCORE_NOT_PORTED."`: `{$coveredBy}`");
    })->with([
        'no such Rust test' => 'money::tests::it_was_deleted',
        'a failing Rust test' => 'money::tests::it_rounds',
        'an ignored Rust test' => 'money::tests::it_is_slow',
        'a portable test failing against Rust' => SCORE_FAILS_ON_RUST,
    ]);

    test('it does not count when the portable test it names is vacuous', function () {
        $options = [...coveredByFixture(SCORE_PASSES_EVERYWHERE), '--rust-exercised' => [SCORE_FIXTURES.'/rust-exercised-vacuous.jsonl']];

        $this->artisan('parity:score', $options)->assertSuccessful();

        expect(scorecard()['behaviour']['by_proof']['covered_by'])->toBe(0);
    });
});

/**
 * The fixture, with these tests and inventory items out of scope.
 *
 * @param  array<string, string>  $tests
 * @param  array<string, string>  $inventory
 * @return array<string, mixed>
 */
function outOfScopeFixture(array $tests = [], array $inventory = []): array
{
    $options = scoreFixture();
    File::put(base_path(SCORE_SCRATCH.'/out-of-scope.json'), json_encode(['tests' => (object) $tests, 'inventory' => (object) $inventory]));

    return $options;
}

describe('out of scope', function () {
    test('tests (by file or ID) and items leave the figures, and show apart with their reasons', function () {
        $this->artisan('parity:score', outOfScopeFixture(
            ['tests/Unit/AUnitTest.php' => 'PHP tooling', SCORE_BROWSER => 'one-off'],
            ['command:demo:run' => 'one-off', 'route:GET /fixture-b' => 'PHP tooling'],
        ))->assertSuccessful();

        expect(scorecard()['behaviour'])->toMatchArray(['passing' => 2, 'php_passing' => 6])
            ->and(scorecard()['inventory'])->toMatchArray(['items' => 2, 'done' => 1, 'partial' => 0])
            ->and(scorecard()['coverage'])->toMatchArray(['items' => 2, 'covered' => 1, 'gaps' => 0, 'gaps_by_kind' => []])
            ->and(scorecard()['out_of_scope'])->toBe([
                'tests' => 4,
                'items' => 2,
                'reasons' => ['tests/Unit/AUnitTest.php' => 'PHP tooling', SCORE_BROWSER => 'one-off', 'command:demo:run' => 'one-off', 'route:GET /fixture-b' => 'PHP tooling'],
            ])
            ->and(scorecard()['baseline']['newly_passing'])->toBe([])
            ->and(scorecard()['unknown_tests'])->toBe(['tests/Feature/GoneTest.php::it was removed'])
            ->and(scorecardMarkdown())
            ->toContain('| Out of scope | 4 tests, 2 items |')
            ->toContain('- `tests/Unit/AUnitTest.php`: PHP tooling');
    });

    test('a baseline test put out of scope is a regression', function () {
        $this->artisan('parity:score', outOfScopeFixture([SCORE_PASSES_EVERYWHERE => 'reason']))->assertSuccessful();

        expect(scorecard()['baseline']['regressions'])->toContain(SCORE_PASSES_EVERYWHERE);
    });

    test('refuses an entry that matches nothing or has no reason', function (array $tests, array $inventory, string $message) {
        $this->artisan('parity:score', outOfScopeFixture($tests, $inventory))
            ->expectsOutputToContain($message)
            ->assertExitCode(2);
    })->with([
        'a deleted test file' => [['tests/Feature/GoneTest.php' => 'reason'], [], 'naming no test or test file'],
        'a directory' => [['tests/Unit' => 'reason'], [], 'naming no test or test file'],
        'a pattern' => [['tests/Unit/*' => 'reason'], [], 'naming no test or test file'],
        'a deleted item' => [[], ['command:gone' => 'reason'], 'naming no inventory item'],
        'no reason' => [[SCORE_BROWSER => ' '], [], 'each with a reason'],
    ]);
});
