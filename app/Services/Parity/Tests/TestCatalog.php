<?php

namespace App\Services\Parity\Tests;

use Symfony\Component\Finder\Finder;

/**
 * Every Pest test of the project with its stable ID and parity classification:
 * the content of `parity/tests.json`.
 */
final readonly class TestCatalog
{
    public function __construct(
        private TestFileScanner $scanner = new TestFileScanner,
        private TestClassifier $classifier = new TestClassifier,
    ) {}

    /**
     * @return array{
     *     tests: list<array{id: string, file: string, suite: string, class: string, reasons: list<string>, rust_port: string|null, covered_by?: string}>,
     *     dynamic_names: list<string>,
     *     duplicate_ids: list<string>,
     *     unknown_overrides: list<string>,
     * }
     */
    public function build(string $root, ClassificationOverrides $overrides): array
    {
        $calls = new CallFinder;
        $helpers = new HelperFunctionIndex($calls);
        $discovered = [];
        $suiteHooks = [];

        foreach ($this->files($root) as $file => $suite) {
            $ast = $this->scanner->parse((string) file_get_contents("{$root}/{$file}"));
            $helpers->add($ast);

            if ($suite === null) {
                $suiteHooks = $this->scanner->suiteHooks($ast);
            } else {
                $discovered = [...$discovered, ...$this->scanner->tests($file, $suite, $ast)];
            }
        }

        $tests = [];
        $duplicates = [];

        foreach ($discovered as $test) {
            if (isset($tests[$test->id])) {
                $duplicates[] = $test->id;

                continue;
            }

            $scope = [...$test->scope, ...$suiteHooks[$test->suite->value] ?? []];
            $classification = $this->classifier->classify(new TestScope($test->suite, $calls->in($helpers->expand($scope))));

            $tests[$test->id] = [
                'id' => $test->id,
                'file' => $test->file,
                'suite' => $test->suite->value,
                ...$overrides->apply($test->id, $classification),
                'rust_port' => $overrides->rustPort($test->id),
                ...array_filter(['covered_by' => $overrides->coveredBy($test->id)]),
            ];
        }

        ksort($tests, SORT_STRING);

        return [
            'tests' => array_values($tests),
            'dynamic_names' => array_values(array_map(
                fn (DiscoveredTest $test): string => "{$test->file}:{$test->line}",
                array_filter($discovered, fn (DiscoveredTest $test): bool => ! $test->hasStaticName),
            )),
            'duplicate_ids' => $duplicates,
            'unknown_overrides' => $overrides->unknown(array_keys($tests)),
        ];
    }

    /**
     * Test files by suite, plus `tests/Pest.php` (suite null) for its helper functions and suite hooks.
     *
     * @return iterable<string, Suite|null>
     */
    private function files(string $root): iterable
    {
        if (is_file("{$root}/tests/Pest.php")) {
            yield 'tests/Pest.php' => null;
        }

        $directories = array_filter(
            array_map(fn (Suite $suite): string => "{$root}/tests/{$suite->value}", Suite::cases()),
            is_dir(...),
        );

        if ($directories === []) {
            return;
        }

        $finder = Finder::create()->files()->in($directories)->name('*Test.php')->sortByName();

        foreach ($finder as $file) {
            $relative = 'tests/'.str_replace(DIRECTORY_SEPARATOR, '/', substr($file->getRealPath(), strlen(realpath("{$root}/tests")) + 1));

            yield $relative => Suite::fromPath($relative);
        }
    }
}
