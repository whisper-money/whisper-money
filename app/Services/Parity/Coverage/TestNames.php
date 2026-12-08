<?php

namespace App\Services\Parity\Coverage;

use App\Services\Parity\Tests\TestIdentifier;
use JsonException;

/**
 * Translates the test names coverage data records into the stable test IDs
 * of `parity/tests.json`. The coverage name is lossy (Pest flattens the
 * description into a method name), so one name may stand for several IDs.
 */
final readonly class TestNames
{
    /**
     * @param  array<string, list<string>>  $ids  coverage name → test IDs
     */
    private function __construct(private array $ids) {}

    /**
     * @param  iterable<string>  $ids
     */
    private static function of(iterable $ids): self
    {
        $byName = [];

        foreach ($ids as $id) {
            $byName[TestIdentifier::coverageName($id)][] = $id;
        }

        return new self($byName);
    }

    /**
     * @throws JsonException
     */
    public static function fromCatalog(string $path): self
    {
        /** @var list<array{id: string}> $tests */
        $tests = json_decode((string) file_get_contents($path), true, flags: JSON_THROW_ON_ERROR);

        return self::of(array_column($tests, 'id'));
    }

    /**
     * The IDs of the test coverage data names $name (a dataset row included), or none.
     *
     * @return list<string>
     */
    public function idsOf(string $name): array
    {
        return $this->ids[TestIdentifier::withoutDataset($name)] ?? [];
    }

    /**
     * Whether $name stands for more than one test ID: Pest flattened their names into the same method name.
     */
    public function isAmbiguous(string $name): bool
    {
        return count($this->idsOf($name)) > 1;
    }
}
