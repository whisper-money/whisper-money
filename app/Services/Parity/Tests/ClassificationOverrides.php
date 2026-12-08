<?php

namespace App\Services\Parity\Tests;

use InvalidArgumentException;

/**
 * Hand-written corrections to the static classification, keyed by test ID:
 * `{"tests/Feature/FooTest.php::it does x": {"class": "portable", "reason": "..."}}`.
 * Applied after the rules, so they always win.
 */
final readonly class ClassificationOverrides
{
    /**
     * @param  array<string, array{class: string, reason: string}>  $overrides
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
            if (! is_array($override) || Portability::tryFrom($override['class'] ?? '') === null || ! is_string($override['reason'] ?? null)) {
                throw new InvalidArgumentException("{$path}: override for \"{$id}\" needs a class (portable|in-process) and a reason.");
            }
        }

        /** @var array<string, array{class: string, reason: string}> $decoded */
        return new self($decoded);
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
