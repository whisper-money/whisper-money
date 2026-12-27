<?php

namespace Tests\Fixtures\Parity\Coverage;

use SebastianBergmann\CodeCoverage\Data\ProcessedCodeCoverageData;
use SebastianBergmann\CodeCoverage\Serialization\Serializer;

/**
 * Writes a small per-test coverage file in the format `pest --coverage-php`
 * writes, so the coverage mapping can be tested without running a suite.
 */
final class CoverageFile
{
    /**
     * @param  array<string, array<int, list<string>>>  $executed  file (relative to $basePath) → line → names of
     *                                                             the tests that executed it
     */
    public static function data(array $executed): ProcessedCodeCoverageData
    {
        $tests = [];
        $lines = [];

        foreach ($executed as $file => $byLine) {
            foreach ($byLine as $line => $names) {
                $lines[$file][$line] = [];

                foreach ($names as $name) {
                    $tests[$name] ??= count($tests);
                    $lines[$file][$line][$tests[$name]] = 1;
                }
            }
        }

        $data = new ProcessedCodeCoverageData;
        $data->setTestIds(array_flip($tests));
        $data->setLineCoverage($lines);

        return $data;
    }

    /**
     * @param  array<string, array<int, list<string>>>  $executed  see data()
     */
    public static function write(string $path, string $basePath, array $executed): void
    {
        $data = self::data($executed);
        $serialized = serialize([
            'buildInformation' => [
                'timestamp' => 'fixture',
                'runtime' => ['name' => 'PHP', 'version' => PHP_VERSION, 'vendorUrl' => 'https://www.php.net/'],
                'phpCodeCoverage' => [
                    'version' => 'fixture',
                    'serializationFormat' => Serializer::SERIALIZATION_FORMAT,
                    'driverInformation' => ['name' => 'PCOV', 'version' => 'fixture'],
                ],
            ],
            'basePath' => $basePath,
            'codeCoverage' => $data,
            'testResults' => [],
        ]);

        file_put_contents($path, '<?php // phpunit/php-code-coverage serialization format '.Serializer::SERIALIZATION_FORMAT.PHP_EOL
            ."return \\unserialize(<<<'END_OF_COVERAGE_SERIALIZATION'".PHP_EOL.$serialized.PHP_EOL
            .'END_OF_COVERAGE_SERIALIZATION'.PHP_EOL.');');
    }
}
