<?php

namespace App\Console\Commands;

use App\Services\Parity\JsonFile;
use App\Services\Parity\Score\Baseline;
use App\Services\Parity\Score\InvalidScoreInputException;
use App\Services\Parity\Score\Scorecard;
use App\Services\Parity\Score\ScorecardCalculator;
use App\Services\Parity\Score\ScorecardMarkdown;
use App\Services\Parity\Score\ScoreInputs;
use App\Services\Parity\Score\Waivers;
use Illuminate\Console\Command;

/**
 * Scores how far the Rust backend is from the PHP one, from the parity files under `parity/`
 * and the results of the test runs, into `parity/scorecard.json` and `parity/SCORECARD.md`.
 * `--check` is the ratchet CI enforces; `--update-baseline` locks in what passes now.
 */
class ParityScoreCommand extends Command
{
    protected $signature = 'parity:score
        {--php-junit=* : JUnit report(s) of the Pest run(s) against PHP (shards, browser); globs allowed [default: build/parity/php-junit*.xml]}
        {--rust-junit=* : JUnit report(s) of the Pest run(s) against Rust (shards, browser); globs allowed [default: build/parity/rust-junit*.xml]}
        {--cargo=* : `cargo test` output(s), human or libtest JSON; globs allowed; optional [default: build/parity/cargo-test*.txt]}
        {--rust-exercised=* : Sidecar(s) of the rust-mode run(s): the tests that reached a Rust route; globs allowed [default: build/parity/rust-exercised*.jsonl]}
        {--tests=parity/tests.json : The test catalog}
        {--inventory=parity/inventory.json : The inventory}
        {--coverage=parity/coverage.json : The tests covering each inventory item}
        {--gaps=parity/gaps.json : The inventory items no test covers}
        {--schema=parity/schema-diff.json : The schema diff}
        {--baseline=parity/baseline.json : The tests that must keep passing against Rust, and the schema floor}
        {--waivers=parity/waivers.json : Baseline tests allowed to fail, with a reason}
        {--scope=parity/out-of-scope.json : The tests and inventory items left out of the score, with a reason}
        {--json=parity/scorecard.json : Where to write the scorecard}
        {--markdown=parity/SCORECARD.md : Where to write the scorecard as Markdown}
        {--rust=rust/src : Where the Rust `// @parity` markers are, for the inventory check}
        {--check : Fail on a regression, a schema % below the floor, or a stale inventory}
        {--update-baseline : Add the tests passing now to the baseline and raise the schema floor}
        {--prune-vacuous : With --update-baseline, also remove the baseline tests vacuous in this run, waiving them (measurement fixes only)}';

    protected $description = 'Score the Rust backend\'s parity with PHP (behaviour, inventory, schema) into parity/SCORECARD.md, and enforce the baseline';

    protected $help = <<<'HELP'
        Produce the inputs first (paths are the defaults):

          ./vendor/bin/pest --parallel --exclude-testsuite=Browser --log-junit=build/parity/php-junit.xml
          rm -f build/parity/rust-exercised-*.jsonl
          composer test:rust -- --parallel --log-junit=build/parity/rust-junit.xml
          (cd rust && cargo test --features test-hooks) > build/parity/cargo-test.txt 2>&1

        Browser tests and shards add more reports on each side (`build/parity/rust-junit-browser-1.xml`,
        `build/parity/php-junit-browser-1.xml`…): the default globs pick them up. A test is passing against Rust when it is portable and passes
        in a rust-mode report (one skipped there, or missing from them, counts as failing; a test with
        a dataset fails when any row does), or when it is in-process and
        its `rust_port` in parity/tests.json (a Rust test name as `cargo test` prints it, without
        the module of its file for one of rust/tests/: `it_lists`, not `accounts::it_lists`) passes,
        or the test its `covered_by` names does: a Rust test or cross-check, or the ID of a portable
        test, that already exercises the same behaviour. Those are counted apart.

        The tests and items of parity/out-of-scope.json count nowhere. A baseline test put there is
        a regression until it is waived, and an entry matching nothing is an error.

        A portable test passing against Rust only counts when the rust-mode run's sidecar
        (`build/parity/rust-exercised-*.jsonl`, written by the Pest driver) shows one of its requests
        reached a route Rust implements. Otherwise it is vacuous (Rust answered from its fallback,
        for a route it lacks, or the test sent it nothing): reported apart, not passing, never
        added to the baseline.

        --check fails when a baseline test no longer passes and has no waiver in parity/waivers.json
        ({"test ID": "reason"}), when the schema % is below the baseline's floor, or when
        parity/inventory.json is stale; it writes the scorecard either way, and exits with 2 instead
        of 1 when an input is missing or malformed. A renamed or deleted baseline test counts as a
        regression until it is waived. --update-baseline (not with --check) adds the passing tests to parity/baseline.json
        when they pass on PHP too (it never removes one: waive it instead) and raises the floor to the schema % now.

        --prune-vacuous (with --update-baseline) also removes the baseline tests vacuous in this run,
        and waives each with "vacuous: never exercised Rust", which the CI check on baseline
        removals requires. It fixes the measurement, as when vacuous tests got into the baseline
        before the sidecar existed; never use it to drop a test that stopped passing.
        HELP;

    private const array DEFAULT_RUNS = [
        'php-junit' => 'build/parity/php-junit*.xml',
        'rust-junit' => 'build/parity/rust-junit*.xml',
        'cargo' => 'build/parity/cargo-test*.txt',
        'rust-exercised' => 'build/parity/rust-exercised*.jsonl',
    ];

    public function handle(ScorecardCalculator $calculator, ScorecardMarkdown $markdown): int
    {
        if ($this->option('check') && $this->option('update-baseline')) {
            $this->components->error('--check and --update-baseline don\'t go together: a baseline raised to what passes now always passes the check.');

            return self::INVALID;
        }

        if ($this->option('prune-vacuous') && ! $this->option('update-baseline')) {
            $this->components->error('--prune-vacuous only goes with --update-baseline.');

            return self::INVALID;
        }

        try {
            $inputs = $this->inputs();
        } catch (InvalidScoreInputException $exception) {
            $this->components->error($exception->getMessage());

            return self::INVALID;
        }

        $progress = self::SUCCESS;

        if ($this->option('update-baseline')) {
            $inputs = $this->updateBaseline($calculator, $inputs);
            $progress = ParityProgressCommand::refreshFrom($this, [
                'tests' => (string) $this->option('tests'),
                'inventory' => (string) $this->option('inventory'),
                'baseline' => (string) $this->option('baseline'),
                'scope' => (string) $this->option('scope'),
            ]);
        }

        $scorecard = $calculator->calculate($inputs);

        JsonFile::put($this->path('json'), $scorecard->encode());
        JsonFile::put($this->path('markdown'), $markdown->render($scorecard));

        $this->summary($scorecard->data);
        $this->components->info("Wrote {$this->option('json')} and {$this->option('markdown')}.");

        return $this->option('check') ? $this->check($scorecard) : $progress;
    }

    /**
     * @throws InvalidScoreInputException
     */
    private function inputs(): ScoreInputs
    {
        return ScoreInputs::fromFiles(
            array_map($this->path(...), [
                'tests' => 'tests', 'inventory' => 'inventory', 'coverage' => 'coverage', 'gaps' => 'gaps',
                'schema' => 'schema', 'baseline' => 'baseline', 'waivers' => 'waivers', 'scope' => 'scope',
            ]),
            [
                'php' => $this->runs('php-junit', required: true),
                'rust' => $this->runs('rust-junit', required: true),
                'cargo' => $this->cargoRuns(),
                'exercised' => $this->runs('rust-exercised', required: true),
            ],
        );
    }

    /**
     * @return list<string>
     *
     * @throws InvalidScoreInputException
     */
    private function cargoRuns(): array
    {
        $files = $this->runs('cargo', required: false);

        if ($files === []) {
            $this->components->warn('No `cargo test` results: in-process tests ported to Rust count as not passing.');
        }

        return $files;
    }

    /**
     * The files an option names, globs expanded, or its default when not given.
     *
     * @return list<string>
     *
     * @throws InvalidScoreInputException when a pattern given matches nothing, or a required default does
     */
    private function runs(string $option, bool $required): array
    {
        $given = (array) $this->option($option);
        $files = [];

        foreach ($given === [] ? [self::DEFAULT_RUNS[$option]] : $given as $pattern) {
            $matches = glob($this->absolute($pattern)) ?: [];

            if ($matches === [] && ($given !== [] || $required)) {
                throw new InvalidScoreInputException("--{$option}: no file matches {$pattern}. `php artisan parity:score --help` shows how to produce it.");
            }

            $files = [...$files, ...$matches];
        }

        sort($files, SORT_STRING);

        return array_values(array_unique($files));
    }

    private function updateBaseline(ScorecardCalculator $calculator, ScoreInputs $inputs): ScoreInputs
    {
        $now = $calculator->calculate($inputs);
        $baseline = $inputs->baseline->raisedTo($now->passing, $now->schemaPercent());
        $waivers = $inputs->waivers;

        if ($this->option('prune-vacuous')) {
            $pruned = array_values(array_intersect($baseline->tests, $now->vacuous()));
            $baseline = $baseline->without($pruned);
            $waivers = $waivers->adding($pruned, Waivers::VACUOUS);

            JsonFile::put($this->path('waivers'), $waivers->encode());
            $this->components->info('Removed '.count($pruned)." vacuous tests from {$this->option('baseline')}, waived in {$this->option('waivers')}.");
        }

        JsonFile::put($this->path('baseline'), $baseline->encode());

        $added = count(array_diff($baseline->tests, $inputs->baseline->tests));
        $this->components->info("Added {$added} tests to {$this->option('baseline')} (".count($baseline->tests)." in all); schema floor {$baseline->schemaFloor} %.");

        return $inputs->withBaseline($baseline, $waivers);
    }

    /**
     * Says why the ratchet fails, if it does.
     */
    private function check(Scorecard $scorecard): int
    {
        $passes = true;
        $regressions = $scorecard->regressions();

        if ($regressions !== []) {
            $passes = false;
            $this->components->error(count($regressions).' baseline tests no longer pass against Rust. Fix them, or waive them with a reason in '.$this->option('waivers').':');
            $vacuous = array_flip($scorecard->vacuous());
            $this->components->bulletList(array_map(fn (string $id): string => isset($vacuous[$id]) ? "{$id} (vacuous: passed without reaching a Rust route)" : $id, $regressions));
        }

        if ($scorecard->schemaPercent() < $scorecard->schemaFloor()) {
            $passes = false;
            $this->components->error("The schema is {$scorecard->schemaPercent()} % identical, below the floor of {$scorecard->schemaFloor()} % in {$this->option('baseline')}.");
        }

        if ($this->call('parity:inventory', ['--check' => true, '--output' => $this->option('inventory'), '--rust' => $this->option('rust')]) !== self::SUCCESS) {
            $passes = false;
        }

        if ($passes) {
            $this->components->info('The parity check passes.');
        }

        return $passes ? self::SUCCESS : self::FAILURE;
    }

    /**
     * @param  array<string, mixed>  $data
     */
    private function summary(array $data): void
    {
        $percent = fn (?float $value): string => $value === null ? 'n/a' : "{$value} %";

        $this->table(['Metric', 'Score', 'Detail'], [
            ['Behaviour parity', $percent($data['behaviour']['percent']), "{$data['behaviour']['passing']} / {$data['behaviour']['php_passing']} tests passing on PHP"],
            ['Covered by', $data['behaviour']['by_proof']['covered_by'], 'of those, through covered_by; '.$data['behaviour']['by_proof']['ported'].' ported'],
            ['Inventory', $percent($data['inventory']['percent']), "{$data['inventory']['done']} done, {$data['inventory']['partial']} partial / {$data['inventory']['items']} items"],
            ['Schema', $percent($data['schema']['percent']), "floor {$data['schema']['floor']} %"],
            ['Regressions', count($data['baseline']['regressions']), count($data['baseline']['newly_passing']).' newly passing'],
            ['Vacuous', $data['vacuous']['count'], 'passing against Rust without reaching a Rust route'],
            ['Out of scope', $data['out_of_scope']['tests'], "tests, and {$data['out_of_scope']['items']} inventory items: not counted"],
            ['Failing on PHP', count($data['php_failures']), ''],
        ]);
    }

    private function path(string $option): string
    {
        return $this->absolute((string) $this->option($option));
    }

    private function absolute(string $path): string
    {
        return str_starts_with($path, '/') ? $path : base_path($path);
    }
}
