<?php

namespace App\Console\Commands;

use App\Services\Parity\JsonFile;
use App\Services\Parity\Score\Baseline;
use App\Services\Parity\Score\InvalidScoreInputException;
use App\Services\Parity\Score\ScorecardCalculator;
use App\Services\Parity\Score\ScorecardMarkdown;
use App\Services\Parity\Score\ScoreInputs;
use Illuminate\Console\Command;

/**
 * Scores how far the Rust backend is from the PHP one, from the parity files under `parity/`
 * and the results of the test runs, into `parity/scorecard.json` and `parity/SCORECARD.md`.
 * `--check` is the ratchet CI enforces; `--update-baseline` locks in what passes now.
 */
class ParityScoreCommand extends Command
{
    protected $signature = 'parity:score
        {--php-junit=* : JUnit report(s) of the Pest run against PHP; globs allowed [default: build/parity/php-junit.xml]}
        {--rust-junit=* : JUnit report(s) of the Pest run(s) against Rust (shards, browser); globs allowed [default: build/parity/rust-junit*.xml]}
        {--cargo=* : `cargo test` output(s), human or libtest JSON; globs allowed; optional [default: build/parity/cargo-test*.txt]}
        {--tests=parity/tests.json : The test catalog}
        {--inventory=parity/inventory.json : The inventory}
        {--coverage=parity/coverage.json : The tests covering each inventory item}
        {--gaps=parity/gaps.json : The inventory items no test covers}
        {--schema=parity/schema-diff.json : The schema diff}
        {--baseline=parity/baseline.json : The tests that must keep passing against Rust, and the schema floor}
        {--waivers=parity/waivers.json : Baseline tests allowed to fail, with a reason}
        {--json=parity/scorecard.json : Where to write the scorecard}
        {--markdown=parity/SCORECARD.md : Where to write the scorecard as Markdown}
        {--rust=rust/src : Where the Rust `// @parity` markers are, for the inventory check}
        {--check : Fail on a regression, a schema % below the floor, or a stale inventory}
        {--update-baseline : Add the tests passing now to the baseline and raise the schema floor}';

    protected $description = 'Score the Rust backend\'s parity with PHP (behaviour, inventory, schema) into parity/SCORECARD.md, and enforce the baseline';

    protected $help = <<<'HELP'
        Produce the inputs first (paths are the defaults):

          ./vendor/bin/pest --parallel --exclude-testsuite=Browser --log-junit=build/parity/php-junit.xml
          composer test:rust -- --parallel --log-junit=build/parity/rust-junit.xml
          (cd rust && cargo test --features test-hooks) > build/parity/cargo-test.txt 2>&1

        Browser tests and shards add more `--rust-junit` reports (`build/parity/rust-junit-browser-1.xml`…);
        give the PHP side's the same way. A test is passing against Rust when it is portable and passes
        in a rust-mode report (one missing from them counts as failing), or when it is in-process and
        its `rust_port` in parity/tests.json (a Rust test name as `cargo test` prints it) passes.

        --check fails when a baseline test no longer passes and has no waiver in parity/waivers.json
        ({"test ID": "reason"}), when the schema % is below the baseline's floor, or when
        parity/inventory.json is stale. --update-baseline adds the passing tests to parity/baseline.json
        (it never removes one: waive it instead) and raises the floor to the schema % now.
        HELP;

    private const array DEFAULT_RUNS = [
        'php-junit' => 'build/parity/php-junit.xml',
        'rust-junit' => 'build/parity/rust-junit*.xml',
        'cargo' => 'build/parity/cargo-test*.txt',
    ];

    public function handle(ScorecardCalculator $calculator, ScorecardMarkdown $markdown): int
    {
        try {
            $inputs = $this->inputs();
        } catch (InvalidScoreInputException $exception) {
            $this->components->error($exception->getMessage());

            return self::INVALID;
        }

        if ($this->option('update-baseline')) {
            $inputs = $this->updateBaseline($calculator, $inputs);
        }

        $scorecard = $calculator->calculate($inputs);

        JsonFile::put($this->path('json'), $scorecard->encode());
        JsonFile::put($this->path('markdown'), $markdown->render($scorecard));

        $this->summary($scorecard->data);
        $this->components->info("Wrote {$this->option('json')} and {$this->option('markdown')}.");

        return $this->option('check') ? $this->check($scorecard->regressions(), $scorecard->schemaPercent(), $scorecard->schemaFloor()) : self::SUCCESS;
    }

    /**
     * @throws InvalidScoreInputException
     */
    private function inputs(): ScoreInputs
    {
        return ScoreInputs::fromFiles(
            array_map($this->path(...), [
                'tests' => 'tests', 'inventory' => 'inventory', 'coverage' => 'coverage', 'gaps' => 'gaps',
                'schema' => 'schema', 'baseline' => 'baseline', 'waivers' => 'waivers',
            ]),
            [
                'php' => $this->runs('php-junit', required: true),
                'rust' => $this->runs('rust-junit', required: true),
                'cargo' => $this->runs('cargo', required: false),
            ],
        );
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

        JsonFile::put($this->path('baseline'), $baseline->encode());

        $added = count($baseline->tests) - count($inputs->baseline->tests);
        $this->components->info("Added {$added} tests to {$this->option('baseline')} ({$this->number(count($baseline->tests))} in all); schema floor {$baseline->schemaFloor} %.");

        return new ScoreInputs(
            $inputs->tests, $inputs->inventory, $inputs->coverage, $inputs->gaps, $inputs->schema,
            $inputs->php, $inputs->rust, $inputs->cargo, $baseline, $inputs->waivers,
        );
    }

    /**
     * @param  list<string>  $regressions
     */
    private function check(array $regressions, float $schemaPercent, float $schemaFloor): int
    {
        $failures = [];

        if ($regressions !== []) {
            $failures[] = count($regressions).' baseline tests no longer pass against Rust. Fix them, or waive them with a reason in '.$this->option('waivers').':';
            $this->components->error(end($failures));
            $this->components->bulletList($regressions);
        }

        if ($schemaPercent < $schemaFloor) {
            $failures[] = "The schema is {$schemaPercent} % identical, below the floor of {$schemaFloor} % in {$this->option('baseline')}.";
            $this->components->error(end($failures));
        }

        if ($this->call('parity:inventory', ['--check' => true, '--output' => $this->option('inventory'), '--rust' => $this->option('rust')]) !== self::SUCCESS) {
            $failures[] = 'The inventory is stale.';
        }

        if ($failures === []) {
            $this->components->info('The parity check passes.');

            return self::SUCCESS;
        }

        return self::FAILURE;
    }

    /**
     * @param  array<string, mixed>  $data
     */
    private function summary(array $data): void
    {
        $percent = fn (?float $value): string => $value === null ? 'n/a' : "{$value} %";

        $this->table(['Metric', 'Score', 'Detail'], [
            ['Behaviour parity', $percent($data['behaviour']['percent']), "{$data['behaviour']['passing']} / {$data['behaviour']['php_passing']} tests passing on PHP"],
            ['Inventory', $percent($data['inventory']['percent']), "{$data['inventory']['done']} done, {$data['inventory']['partial']} partial / {$data['inventory']['items']} items"],
            ['Schema', $percent($data['schema']['percent']), "floor {$data['schema']['floor']} %"],
            ['Regressions', count($data['baseline']['regressions']), count($data['baseline']['newly_passing']).' newly passing'],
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

    private function number(int $number): string
    {
        return number_format($number);
    }
}
