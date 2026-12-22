<?php

namespace App\Services\Parity\Score;

/**
 * `parity/out-of-scope.json`: what the Rust backend will never have to do, because it goes away
 * with PHP (the parity tooling itself) or is run once before the cutover, each with a reason
 * reviewed in the PR that adds it. `tests` names test files or single test IDs, `inventory`
 * item ids; both exactly, never by pattern, so no product test is left out unseen.
 */
final readonly class OutOfScope
{
    /**
     * @param  array<string, string>  $tests  reasons by test file or test ID
     * @param  array<string, string>  $inventory  reasons by inventory item id
     */
    public function __construct(public array $tests = [], public array $inventory = []) {}

    /**
     * Nothing is out of scope when there is no file.
     *
     * @throws InvalidScoreInputException when the file is malformed or an entry has no reason
     */
    public static function fromFile(string $path): self
    {
        if (! is_file($path)) {
            return new self;
        }

        return new self(self::reasons($path, 'tests'), self::reasons($path, 'inventory'));
    }

    /**
     * The tests of the catalog Rust has to pass.
     *
     * @template TTest of array{id: string, file: string}
     *
     * @param  list<TTest>  $catalog
     * @return list<TTest>
     *
     * @throws InvalidScoreInputException when an entry names no test of the catalog
     */
    public function testsInScope(array $catalog): array
    {
        self::refuseUnknown($this->tests, [...array_column($catalog, 'id'), ...array_column($catalog, 'file')], 'test or test file');

        return array_values(array_filter(
            $catalog,
            fn (array $test): bool => ! isset($this->tests[$test['id']]) && ! isset($this->tests[$test['file']]),
        ));
    }

    /**
     * The inventory items Rust has to implement.
     *
     * @template TItem of array{id: string}
     *
     * @param  list<TItem>  $items
     * @return list<TItem>
     *
     * @throws InvalidScoreInputException when an entry names no item of the inventory
     */
    public function itemsInScope(array $items): array
    {
        self::refuseUnknown($this->inventory, array_column($items, 'id'), 'inventory item');

        return array_values(array_filter($items, fn (array $item): bool => ! isset($this->inventory[$item['id']])));
    }

    /**
     * @return array<string, string>
     *
     * @throws InvalidScoreInputException
     */
    private static function reasons(string $path, string $key): array
    {
        $reasons = ScoreInputs::json($path, $key);

        foreach ($reasons as $name => $reason) {
            if (! is_string($name) || ! is_string($reason) || trim($reason) === '') {
                throw new InvalidScoreInputException("{$path}: `{$key}` must be a JSON object of {\"name\": \"reason\"}, each with a reason.");
            }
        }

        /** @var array<string, string> $reasons */
        return $reasons;
    }

    /**
     * An entry left behind by a rename would stop excluding what it was reviewed for, unseen.
     *
     * @param  array<string, string>  $entries
     * @param  list<string>  $known
     *
     * @throws InvalidScoreInputException
     */
    private static function refuseUnknown(array $entries, array $known, string $what): void
    {
        $unknown = array_keys(array_diff_key($entries, array_flip($known)));

        if ($unknown !== []) {
            throw new InvalidScoreInputException("Out-of-scope entries naming no {$what} (renamed or deleted? fix parity/out-of-scope.json): ".implode(', ', $unknown).'.');
        }
    }
}
