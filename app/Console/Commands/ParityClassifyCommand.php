<?php

namespace App\Console\Commands;

use App\Services\Parity\JsonFile;
use App\Services\Parity\Tests\ClassificationOverrides;
use App\Services\Parity\Tests\Portability;
use App\Services\Parity\Tests\Suite;
use App\Services\Parity\Tests\TestCatalog;
use Illuminate\Console\Command;
use Illuminate\Support\Facades\File;
use InvalidArgumentException;

class ParityClassifyCommand extends Command
{
    protected $signature = 'parity:classify
        {--root= : Project root whose tests/ to scan (defaults to this project)}
        {--output=parity/tests.json : Where to write the classification, relative to the root}
        {--overrides=parity/classification-overrides.json : Manual overrides ({id: {class, reason, rust_port?, covered_by?}}), relative to the root}
        {--check : Write nothing; fail when the file on disk is not what the tests generate}';

    protected $description = 'Give every Pest test a stable ID and classify it as portable (runs over HTTP against the Rust server) or in-process';

    public function handle(TestCatalog $catalog): int
    {
        $root = rtrim($this->option('root') ?: base_path(), '/') ?: '/';

        $overridesPath = $this->path($root, $this->option('overrides'));

        try {
            $overrides = ClassificationOverrides::fromFile($overridesPath);
            $result = $catalog->build($root, $overrides);
        } catch (InvalidArgumentException $exception) {
            $this->components->error($exception->getMessage());

            return static::INVALID;
        }

        $output = $this->path($root, $this->option('output'));
        $json = JsonFile::encode($result['tests']);

        if ($this->option('check')) {
            return $this->check($output, $json, $overridesPath, $overrides);
        }

        File::ensureDirectoryExists(dirname($output));

        if (File::put($output, $json) === false) {
            $this->components->error("Could not write {$output}.");

            return static::FAILURE;
        }

        if (! $overrides->isSortedIn($overridesPath)) {
            JsonFile::put($overridesPath, $overrides->encode());
        }

        $this->summary($result['tests']);
        $this->warnAbout('Tests whose name is not a literal string (their ID cannot match JUnit)', $result['dynamic_names']);
        $this->warnAbout('Tests sharing an ID (only the first one is kept)', $result['duplicate_ids']);
        $this->warnAbout("Overrides matching no test in {$this->option('overrides')}", $result['unknown_overrides']);

        $this->components->info(sprintf('Wrote %d tests to %s.', count($result['tests']), $this->option('output')));

        return static::SUCCESS;
    }

    private function check(string $output, string $json, string $overridesPath, ClassificationOverrides $overrides): int
    {
        if (! $overrides->isSortedIn($overridesPath)) {
            $this->components->error("{$this->option('overrides')} is not sorted by test ID: run `php artisan parity:classify` and commit the result.");

            return static::FAILURE;
        }

        if (is_file($output) && File::get($output) === $json) {
            $this->components->info('The test classification is up to date.');

            return static::SUCCESS;
        }

        $this->components->error("{$this->option('output')} is out of date: run `php artisan parity:classify` (after rebasing on the base branch) and commit the result.");

        return static::FAILURE;
    }

    /**
     * An option's path: absolute as given, otherwise relative to the scanned root.
     */
    private function path(string $root, string $path): string
    {
        return str_starts_with($path, '/') ? $path : rtrim($root, '/')."/{$path}";
    }

    /**
     * @param  list<array{suite: string, class: string}>  $tests
     */
    private function summary(array $tests): void
    {
        $rows = [];

        foreach ([...array_map(fn (Suite $suite): string => $suite->value, Suite::cases()), null] as $suite) {
            $inSuite = array_filter($tests, fn (array $test): bool => $suite === null || $test['suite'] === $suite);
            $portable = count(array_filter($inSuite, fn (array $test): bool => $test['class'] === Portability::Portable->value));

            $rows[] = [$suite ?? 'Total', $portable, count($inSuite) - $portable, count($inSuite)];
        }

        $this->table(['Suite', 'portable', 'in-process', 'total'], $rows);
    }

    /**
     * @param  list<string>  $items
     */
    private function warnAbout(string $title, array $items): void
    {
        if ($items === []) {
            return;
        }

        $this->components->warn(sprintf('%s (%d):', $title, count($items)));
        $this->components->bulletList($items);
    }
}
