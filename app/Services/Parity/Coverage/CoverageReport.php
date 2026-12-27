<?php

namespace App\Services\Parity\Coverage;

use SebastianBergmann\CodeCoverage\Data\ProcessedCodeCoverageData;
use SebastianBergmann\CodeCoverage\Serialization\Unserializer;

/**
 * Per-test line coverage of a PHPUnit/Pest run, read from its `--coverage-php`
 * file: which tests executed which lines, with files relative to the repository root.
 */
final readonly class CoverageReport
{
    /**
     * @param  array<string, array<int, array<int, int>|null>>  $lines  file → line → test index → hits
     * @param  array<int, string>  $tests  test index → test name as PHPUnit records it
     * @param  list<string>  $ran  every test the run ran, whether it executed collected code or not
     */
    public function __construct(
        private array $lines,
        private array $tests,
        private array $ran = [],
    ) {}

    /**
     * @param  non-empty-string  $path  a file written by `pest --coverage-php`
     */
    public static function fromFile(string $path, string $root): self
    {
        $serialized = (new Unserializer)->unserialize($path);

        return self::fromData($serialized['codeCoverage'], $serialized['basePath'], $root, array_keys($serialized['testResults']));
    }

    /**
     * @api Builds a report from in-memory data; the tests use it with fixture data.
     *
     * @param  string  $basePath  what the files of $data are relative to
     * @param  string  $root  what the report's files are relative to: the repository root
     * @param  list<string>  $ran  see the constructor
     */
    public static function fromData(ProcessedCodeCoverageData $data, string $basePath, string $root, array $ran = []): self
    {
        $prefix = rtrim($root, '/').'/';
        $lines = [];

        foreach ($data->lineCoverage() as $file => $coverage) {
            $absolute = str_starts_with($file, '/') ? $file : rtrim($basePath, '/').'/'.$file;
            $lines[str_starts_with($absolute, $prefix) ? substr($absolute, strlen($prefix)) : $absolute] = $coverage;
        }

        return new self($lines, $data->testIds(), $ran);
    }

    /**
     * Whether any line of $region is one the run could have executed: not when
     * its file is outside the collected directories, nor when its lines hold
     * no executable code (a bare signature, an empty body).
     */
    public function measures(CodeRegion $region): bool
    {
        foreach ($region->lines as $line) {
            if (is_array($this->lines[$region->file][$line] ?? null)) {
                return true;
            }
        }

        return false;
    }

    /**
     * Names of the tests that executed at least one line of $region.
     *
     * @return list<string>
     */
    public function testsExecuting(CodeRegion $region): array
    {
        $indexes = [];

        foreach ($region->lines as $line) {
            foreach (array_keys($this->lines[$region->file][$line] ?? []) as $index) {
                $indexes[$index] = true;
            }
        }

        return array_values(array_intersect_key($this->tests, $indexes));
    }

    /**
     * Every test of the run, by the name PHPUnit records it under.
     *
     * @return list<string>
     */
    public function testNames(): array
    {
        $names = array_values(array_unique([...$this->ran, ...$this->tests]));
        sort($names, SORT_STRING);

        return $names;
    }
}
