<?php

namespace App\Services\Parity\Tests;

use SimpleXMLElement;

/**
 * Builds the stable ID of a Pest test, `tests/Feature/FooTest.php::describe > nested > it does x`,
 * from either side: the test source, or a `<testcase>` of `pest --log-junit`. Both must agree,
 * because the scorecard joins JUnit results onto the IDs in `parity/tests.json`.
 *
 * A test with a dataset is one ID, not one per row: the JUnit side drops the
 * " with data set ..." suffix Pest appends to each row.
 */
final class TestIdentifier
{
    private const string SEPARATOR = ' > ';

    /**
     * What Pest appends to a test's name for every dataset row: ` with data set "(1)"`,
     * ` with data set "dataset "name""` or ` with data set #0`. The lazy prefix takes the
     * first marker followed by a well-formed suffix, so a marker inside the description
     * or inside the dataset's name does not cut the name in the wrong place.
     */
    private const string DATASET_SUFFIX = '/^(.*?) with data set (?:".*"|#\d+)$/su';

    /**
     * How Pest prefixes a test with each enclosing `describe` (`Pest\Support\Str::describe`).
     */
    private const string DESCRIBE_PREFIX = '/^`(.*?)` → /u';

    /**
     * @param  list<string>  $describes  Enclosing `describe` blocks, outermost first.
     * @param  string  $description  As Pest names it: `it('x')` is "it x", `test('x')` is "x".
     */
    public static function fromSource(string $file, array $describes, string $description): string
    {
        return $file.'::'.implode(self::SEPARATOR, [...$describes, $description]);
    }

    /**
     * @api Consumed by the test suite now and by the scorecard (parity:score) next.
     */
    public static function fromJunitTestcase(SimpleXMLElement $testcase): string
    {
        return self::fromJunit((string) $testcase['file'], (string) $testcase['name']);
    }

    /**
     * @api Consumed by the test suite now and by the scorecard (parity:score) next.
     *
     * @param  string  $location  The testcase's `file` attribute: "tests/Foo/BarTest.php::<name>".
     * @param  string  $name  The testcase's `name` attribute.
     */
    public static function fromJunit(string $location, string $name): string
    {
        $file = explode('::', $location, 2)[0];

        // Pest escapes a comment terminator inside the TestDox attribute it generates.
        $name = str_replace('{@*}', '*/', $name);

        if (preg_match(self::DATASET_SUFFIX, $name, $matches) === 1) {
            $name = $matches[1];
        }

        $describes = [];

        while (preg_match(self::DESCRIBE_PREFIX, $name, $matches) === 1) {
            $describes[] = $matches[1];
            $name = substr($name, strlen($matches[0]));
        }

        return self::fromSource($file, $describes, $name);
    }
}
