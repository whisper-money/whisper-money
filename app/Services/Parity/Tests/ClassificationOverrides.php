<?php

namespace App\Services\Parity\Tests;

use App\Services\Parity\JsonFile;
use InvalidArgumentException;

/**
 * Hand-written corrections to the static classification, keyed by test ID:
 * `{"tests/Feature/FooTest.php::it does x": {"class": "portable", "reason": "..."}}`.
 * Applied after the rules, so they always win. An in-process test ported to
 * `cargo test` also names its port: `"rust_port": "locale::it_detects_x"`, the
 * Rust test as `cargo test` prints it, without the module of its file when it is in `rust/tests/`.
 * One whose behaviour another test already proves against Rust names that test instead:
 * `"covered_by": "..."`, a Rust test or cross-check, or the ID of a portable test.
 */
final readonly class ClassificationOverrides
{
    /**
     * @param  array<string, array{class: string, reason: string, rust_port?: string, covered_by?: string}>  $overrides
     */
    public function __construct(private array $overrides = []) {}

    public static function fromFile(string $path): self
    {
        if (! is_file($path)) {
            return new self;
        }

        $decoded = json_decode((string) file_get_contents($path), true);

        if (! is_array($decoded) || ($decoded !== [] && array_is_list($decoded))) {
            throw new InvalidArgumentException("{$path} is not a JSON object.");
        }

        foreach ($decoded as $id => $override) {
            self::validate($path, (string) $id, $override);
        }

        /** @var array<string, array{class: string, reason: string, rust_port?: string, covered_by?: string}> $decoded */
        return new self($decoded);
    }

    /**
     * Refuses an override without a valid class and a reason, or whose `rust_port` or `covered_by` isn't a
     * test name or doesn't apply.
     *
     * @throws InvalidArgumentException
     */
    private static function validate(string $path, string $id, mixed $override): void
    {
        if (! is_array($override) || Portability::tryFrom($override['class'] ?? '') === null || ! is_string($override['reason'] ?? null)) {
            throw new InvalidArgumentException("{$path}: override for \"{$id}\" needs a class (portable|in-process) and a reason.");
        }

        if (array_key_exists('rust_port', $override) && (! is_string($override['rust_port']) || $override['rust_port'] === '')) {
            throw new InvalidArgumentException("{$path}: override for \"{$id}\" names its rust_port as a Rust test name.");
        }

        if (array_key_exists('covered_by', $override)) {
            self::validateCoveredBy($path, $id, $override);
        }
    }

    /**
     * @param  array<string, mixed>  $override
     *
     * @throws InvalidArgumentException
     */
    private static function validateCoveredBy(string $path, string $id, array $override): void
    {
        if (! is_string($override['covered_by']) || $override['covered_by'] === '') {
            throw new InvalidArgumentException("{$path}: override for \"{$id}\" names in covered_by the test that covers it.");
        }

        if ($override['class'] !== Portability::InProcess->value || isset($override['rust_port'])) {
            throw new InvalidArgumentException("{$path}: override for \"{$id}\" can't have covered_by: it is for in-process tests without a rust_port.");
        }
    }

    /**
     * @param  array{class: string, reasons: list<string>}  $classification
     * @return array{class: string, reasons: list<string>}
     *
     * @throws InvalidArgumentException when a test that can run against Rust itself is said to be covered by another
     */
    public function apply(string $id, array $classification): array
    {
        $override = $this->overrides[$id] ?? null;

        if ($override === null) {
            return $classification;
        }

        if (isset($override['covered_by']) && $classification['class'] === Portability::Portable->value) {
            throw new InvalidArgumentException("Override for \"{$id}\" can't have covered_by: the test is portable, so it has to pass against Rust itself.");
        }

        return [
            'class' => $override['class'],
            'reasons' => [...$classification['reasons'], "override: {$override['reason']}"],
        ];
    }

    /**
     * The Rust test that ports the test, if any, named as in the overrides file.
     */
    public function rustPort(string $id): ?string
    {
        return $this->overrides[$id]['rust_port'] ?? null;
    }

    /**
     * The test that already proves the test's behaviour against Rust, if any.
     */
    public function coveredBy(string $id): ?string
    {
        return $this->overrides[$id]['covered_by'] ?? null;
    }

    /**
     * Whether the file is as {@see self::encode()} writes it, or there is none.
     */
    public function isSortedIn(string $path): bool
    {
        return ! is_file($path) || file_get_contents($path) === $this->encode();
    }

    /**
     * The overrides file sorted by test ID: were new entries appended, any two PRs adding some
     * would conflict on its last lines.
     */
    public function encode(): string
    {
        $overrides = $this->overrides;
        ksort($overrides, SORT_STRING);

        return JsonFile::encode((object) $overrides);
    }

    /**
     * Override IDs that match no test, e.g. after the test was renamed.
     *
     * @param  list<string>  $ids
     * @return list<string>
     */
    public function unknown(array $ids): array
    {
        return array_values(array_diff(array_keys($this->overrides), $ids));
    }
}
