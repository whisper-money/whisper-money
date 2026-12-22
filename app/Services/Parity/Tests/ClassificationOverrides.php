<?php

namespace App\Services\Parity\Tests;

use InvalidArgumentException;

/**
 * Hand-written corrections to the static classification, keyed by test ID:
 * `{"tests/Feature/FooTest.php::it does x": {"class": "portable", "reason": "..."}}`.
 * Applied after the rules, so they always win. An in-process test ported to
 * `cargo test` also names its port: `"rust_port": "locale::it_detects_x"`, the
 * Rust test as `cargo test` prints it, without the module of its file when it is in `rust/tests/`.
 */
final readonly class ClassificationOverrides
{
    /**
     * @param  array<string, array{class: string, reason: string, rust_port?: string}>  $overrides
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

        /** @var array<string, array{class: string, reason: string, rust_port?: string}> $decoded */
        return new self($decoded);
    }

    /**
     * Refuses an override without a valid class and a reason, or with a `rust_port` that isn't a test name.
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
    }

    /**
     * @param  array{class: string, reasons: list<string>}  $classification
     * @return array{class: string, reasons: list<string>}
     */
    public function apply(string $id, array $classification): array
    {
        $override = $this->overrides[$id] ?? null;

        if ($override === null) {
            return $classification;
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
