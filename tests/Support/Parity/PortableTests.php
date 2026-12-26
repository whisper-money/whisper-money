<?php

namespace Tests\Support\Parity;

use App\Services\Parity\Tests\TestIdentifier;
use RuntimeException;

/**
 * The classification `php artisan parity:classify` writes to `parity/tests.json`, read to decide
 * which tests a rust-mode run skips: only portable tests can reach the Rust server over HTTP.
 */
final class PortableTests
{
    private static ?self $default = null;

    /**
     * @param  array<string, array{class: string, reasons: list<string>}>  $tests  Keyed by test ID.
     */
    public function __construct(private readonly array $tests) {}

    public static function default(): self
    {
        return self::$default ??= self::fromFile(dirname(__DIR__, 3).'/parity/tests.json');
    }

    public static function fromFile(string $path): self
    {
        $contents = @file_get_contents($path);

        if ($contents === false) {
            throw new RuntimeException("Cannot read {$path}: run `php artisan parity:classify` first.");
        }

        /** @var list<array{id: string, class: string, reasons: list<string>}> $entries */
        $entries = json_decode($contents, true, flags: JSON_THROW_ON_ERROR);

        $tests = [];

        foreach ($entries as $entry) {
            $tests[$entry['id']] = ['class' => $entry['class'], 'reasons' => $entry['reasons']];
        }

        return new self($tests);
    }

    /**
     * The test ID of a running Pest test, the same one `parity/tests.json` and JUnit use.
     *
     * @param  string  $file  The test file, absolute or relative to the repository root.
     * @param  string  $description  As Pest prints it, describe blocks included.
     */
    public static function idFor(string $file, string $description): string
    {
        $root = dirname(__DIR__, 3).DIRECTORY_SEPARATOR;

        if (str_starts_with($file, $root)) {
            $file = substr($file, strlen($root));
        }

        return TestIdentifier::fromJunit(str_replace(DIRECTORY_SEPARATOR, '/', $file), $description);
    }

    /**
     * Why the test can't run against Rust, or null when it is portable.
     */
    public function skipReason(string $id): ?string
    {
        $test = $this->tests[$id] ?? null;

        if ($test === null) {
            return "Not in parity/tests.json, so not known to be portable to the Rust target: run `php artisan parity:classify`. [{$id}]";
        }

        if ($test['class'] === 'portable') {
            return null;
        }

        $reasons = $test['reasons'] === [] ? 'no reason recorded' : implode(', ', $test['reasons']);

        return "In-process test, it can't run against the Rust target ({$reasons}).";
    }
}
