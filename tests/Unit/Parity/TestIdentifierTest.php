<?php

use App\Services\Parity\Coverage\CoverageReport;
use App\Services\Parity\Tests\Suite;
use App\Services\Parity\Tests\TestFileScanner;
use App\Services\Parity\Tests\TestIdentifier;
use Symfony\Component\Process\Process;

/**
 * The IDs the scanner derives from the source of these files.
 *
 * @param  list<string>  $files
 * @return list<string>
 */
function sourceTestIds(string $root, array $files): array
{
    $scanner = new TestFileScanner;
    $ids = [];

    foreach ($files as $file) {
        $tests = $scanner->tests($file, Suite::fromPath($file) ?? Suite::Unit, $scanner->parse((string) file_get_contents("{$root}/{$file}")));
        $ids = [...$ids, ...array_map(fn ($test) => $test->id, $tests)];
    }

    sort($ids);

    return $ids;
}

/**
 * The IDs read back from the JUnit report of really running these files.
 *
 * @param  list<string>  $files
 * @return list<string>
 */
function junitTestIds(string $root, array $files): array
{
    $report = tempnam(sys_get_temp_dir(), 'parity-junit-');

    // A Unit run needs no database, and a parallel parent run must not leak its
    // worker identity into this child run.
    $process = new Process(
        [PHP_BINARY, 'vendor/bin/pest', ...$files, "--log-junit={$report}"],
        $root,
        ['TESTCONTAINERS' => 'false', 'PARATEST' => false, 'TEST_TOKEN' => false, 'UNIQUE_TEST_TOKEN' => false],
        timeout: 120,
    );
    $process->mustRun();

    $testcases = simplexml_load_file($report)->xpath('//testcase');
    unlink($report);

    $ids = array_values(array_unique(array_map(TestIdentifier::fromJunitTestcase(...), $testcases)));
    sort($ids);

    return $ids;
}

it('joins the file, the describes and the test name', function () {
    expect(TestIdentifier::fromSource('tests/Feature/FooTest.php', [], 'it works'))
        ->toBe('tests/Feature/FooTest.php::it works')
        ->and(TestIdentifier::fromSource('tests/Feature/FooTest.php', ['outer', 'inner'], 'it works'))
        ->toBe('tests/Feature/FooTest.php::outer > inner > it works');
});

it('reads the same ID back from a JUnit testcase', function (string $name, string $id) {
    expect(TestIdentifier::fromJunit("tests/Feature/FooTest.php::{$name}", $name))->toBe("tests/Feature/FooTest.php::{$id}");
})->with([
    'plain' => ['it works', 'it works'],
    'describe' => ['`outer` → it works', 'outer > it works'],
    'nested describes' => ['`outer` → `inner` → it works', 'outer > inner > it works'],
    'backticks inside a describe' => ['`the `pay` gate` → it works', 'the `pay` gate > it works'],
    'named dataset row' => ['it works with data set "dataset "eur""', 'it works'],
    'unnamed dataset row' => ['it works with data set "(1, \'a\')"', 'it works'],
    'numbered dataset row' => ['it works with data set #0', 'it works'],
    'marker inside the dataset name' => ['it works with data set "dataset "a with data set b""', 'it works'],
    'marker inside the description' => ['it reads a with data set label', 'it reads a with data set label'],
    'describe and dataset' => ['`outer` → it works with data set "(1)"', 'outer > it works'],
    'escaped comment terminator' => ['it keeps {@*} as is', 'it keeps */ as is'],
]);

it('derives from source the IDs pest reports in JUnit, for real test files', function () {
    $root = dirname(__DIR__, 3);
    $files = [
        'tests/Fixtures/Parity/IdentifierSampleTest.php',
        'tests/Unit/Support/MoneyTest.php',
        'tests/Unit/Services/CurrencyForTimezoneTest.php',
    ];

    $fromSource = sourceTestIds($root, $files);

    expect($fromSource)->toContain(
        'tests/Fixtures/Parity/IdentifierSampleTest.php::an outer block > an inner `block` > it combines describes and datasets',
        'tests/Fixtures/Parity/IdentifierSampleTest.php::it collapses a named dataset into one test',
        'tests/Fixtures/Parity/IdentifierSampleTest.php::lists a todo as a test',
    )
        ->and(junitTestIds($root, $files))->toBe($fromSource);
});

it('names a test the way coverage data records it', function (string $id, string $name) {
    expect(TestIdentifier::coverageName($id))->toBe($name);
})->with([
    'plain' => ['tests/Feature/FooTest.php::it works', 'P\Tests\Feature\FooTest::__pest_evaluable_it_works'],
    'nested folder' => ['tests/Unit/Parity/BarTest.php::it works', 'P\Tests\Unit\Parity\BarTest::__pest_evaluable_it_works'],
    'describes' => ['tests/Feature/FooTest.php::outer > inner > it works', 'P\Tests\Feature\FooTest::__pest_evaluable__outer__→__inner__→_it_works'],
    'underscores and punctuation' => ['tests/Feature/FooTest.php::it reads snake_case, too', 'P\Tests\Feature\FooTest::__pest_evaluable_it_reads_snake__case__too'],
]);

it('drops the dataset row from a coverage test name', function () {
    expect(TestIdentifier::withoutDataset('P\Tests\FooTest::__pest_evaluable_it_works#(1, \'a\') #2'))->toBe('P\Tests\FooTest::__pest_evaluable_it_works')
        ->and(TestIdentifier::withoutDataset('P\Tests\FooTest::__pest_evaluable_it_works'))->toBe('P\Tests\FooTest::__pest_evaluable_it_works');
});

it('names from source the tests pest records coverage under, for a real test file', function () {
    $root = dirname(__DIR__, 3);
    $file = 'tests/Fixtures/Parity/IdentifierSampleTest.php';
    $report = tempnam(sys_get_temp_dir(), 'parity-coverage-').'.php';

    // Coverage of the sample file itself, so that every test of it records some.
    $process = new Process(
        [PHP_BINARY, '-d', 'pcov.enabled=1', '-d', "pcov.directory={$root}/".dirname($file), 'vendor/bin/pest', $file, '--coverage-filter='.dirname($file), "--coverage-php={$report}"],
        $root,
        ['TESTCONTAINERS' => 'false', 'PARATEST' => false, 'TEST_TOKEN' => false, 'UNIQUE_TEST_TOKEN' => false],
        timeout: 120,
    );
    $process->mustRun();

    $names = CoverageReport::fromFile($report, $root)->testNames();
    unlink($report);

    $fromSource = array_map(TestIdentifier::coverageName(...), sourceTestIds($root, [$file]));
    $recorded = array_values(array_unique(array_map(TestIdentifier::withoutDataset(...), $names)));
    sort($recorded);
    sort($fromSource);

    // A todo never runs, so it records no coverage.
    expect($recorded)->toBe(array_values(array_filter($fromSource, fn (string $name): bool => ! str_contains($name, 'lists_a_todo'))));
})->skip(! extension_loaded('pcov'), 'needs the pcov extension');
