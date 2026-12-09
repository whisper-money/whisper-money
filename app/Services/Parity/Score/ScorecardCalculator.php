<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\Tests\Portability;

/**
 * Works out the scorecard from its inputs (plan §2.5):
 *
 * - behaviour parity: tests passing against Rust (a portable test in the rust-mode Pest
 *   run, an in-process one through its Rust port in `cargo test`) among those passing on PHP;
 *   a portable test that passed without reaching a route Rust implements is vacuous, and
 *   doesn't count;
 * - inventory: done items (a partial one counts half) among all, by kind and by domain;
 * - schema: identical tables, against the floor of the baseline;
 * - the baseline: regressions (baseline tests not passing now and not waived), newly
 *   passing tests (against Rust and on PHP, the oracle: only those may join the baseline),
 *   waivers and the ones no longer needed;
 * - apart: vacuous tests, tests failing on PHP itself, in-process tests without a Rust port, gaps.
 */
final class ScorecardCalculator
{
    public function calculate(ScoreInputs $inputs): Scorecard
    {
        $passing = $this->passing($inputs);
        $vacuous = $this->vacuousTests($inputs);
        $onPhp = array_values(array_filter($inputs->tests, fn (array $test): bool => $inputs->php->passed($test['id'])));
        $phpFailures = $this->phpFailures($inputs);

        return new Scorecard([
            'behaviour' => $this->behaviour($onPhp, $passing),
            'inventory' => $this->inventory($inputs->inventory),
            'coverage' => $this->coverage($inputs),
            'schema' => [
                'percent' => round($inputs->schema['identical_percent'], 1),
                'floor' => $inputs->baseline->schemaFloor,
                'tables' => $inputs->schema['tables'],
                'identical' => $inputs->schema['identical'],
            ],
            'baseline' => $this->baseline($inputs, $passing),
            'vacuous' => [...$this->byFile($vacuous), 'tests' => self::sortedIds($vacuous)],
            'php_failures' => $phpFailures,
            'not_run_on_php' => count($inputs->tests) - count($onPhp) - count($phpFailures),
            'in_process_without_port' => $this->byFile($this->withoutPort($inputs)),
            'unknown_tests' => $this->unknownTests($inputs),
        ], array_values(array_filter(array_keys($passing), $inputs->php->passed(...))));
    }

    /**
     * Portable tests that passed against Rust without any of their requests reaching a route Rust
     * implements: they prove nothing about the Rust code.
     *
     * @return list<array{id: string, file: string}>
     */
    private function vacuousTests(ScoreInputs $inputs): array
    {
        return array_values(array_filter(
            $inputs->tests,
            fn (array $test): bool => $test['class'] === Portability::Portable->value
                && $inputs->rust->passed($test['id'])
                && ! $inputs->exercised->covers($test['id']),
        ));
    }

    /**
     * Test IDs passing against Rust, sorted, as keys.
     *
     * @return array<string, true>
     */
    private function passing(ScoreInputs $inputs): array
    {
        $passing = [];

        foreach ($inputs->tests as $test) {
            $passes = $test['class'] === Portability::Portable->value
                ? $inputs->rust->passed($test['id']) && $inputs->exercised->covers($test['id'])
                : $test['rust_port'] !== null && $inputs->cargo->passed($test['rust_port']);

            if ($passes) {
                $passing[$test['id']] = true;
            }
        }

        ksort($passing, SORT_STRING);

        return $passing;
    }

    /**
     * @param  list<array{id: string, suite: string}>  $onPhp  tests passing on PHP
     * @param  array<string, true>  $passing
     * @return array<string, mixed>
     */
    private function behaviour(array $onPhp, array $passing): array
    {
        $suites = [];

        foreach ($onPhp as $test) {
            $suites[$test['suite']] ??= ['suite' => $test['suite'], 'php_passing' => 0, 'passing' => 0];
            $suites[$test['suite']]['php_passing']++;
            $suites[$test['suite']]['passing'] += isset($passing[$test['id']]) ? 1 : 0;
        }

        ksort($suites, SORT_STRING);
        $total = array_sum(array_column($suites, 'passing'));

        return [
            ...self::share($total, count($onPhp)),
            'passing' => $total,
            'php_passing' => count($onPhp),
            'by_suite' => array_values(array_map(fn (array $row): array => $row + self::share($row['passing'], $row['php_passing']), $suites)),
        ];
    }

    /**
     * @param  list<array{kind: string, source: string, rust_status: string}>  $items
     * @return array<string, mixed>
     */
    private function inventory(array $items): array
    {
        return [
            ...$this->inventoryRow($items),
            'by_kind' => $this->inventoryRows($items, fn (array $item): string => $item['kind'], 'kind'),
            'by_domain' => $this->inventoryRows($items, fn (array $item): string => InventoryDomain::of($item['source']), 'domain'),
        ];
    }

    /**
     * @param  list<array{kind: string, source: string, rust_status: string}>  $items
     * @param  callable(array{kind: string, source: string, rust_status: string}): string  $groupOf
     * @return list<array<string, mixed>>
     */
    private function inventoryRows(array $items, callable $groupOf, string $label): array
    {
        $groups = [];

        foreach ($items as $item) {
            $groups[$groupOf($item)][] = $item;
        }

        ksort($groups, SORT_STRING);

        return array_map(fn (string $name, array $group): array => [$label => $name, ...$this->inventoryRow($group)], array_keys($groups), $groups);
    }

    /**
     * @param  list<array{rust_status: string}>  $items
     * @return array{percent: float|null, items: int, done: int, partial: int, missing: int}
     */
    private function inventoryRow(array $items): array
    {
        $statuses = array_count_values(array_column($items, 'rust_status')) + ['done' => 0, 'partial' => 0];
        $done = $statuses['done'];
        $partial = $statuses['partial'];

        return [
            ...self::share($done + $partial / 2, count($items)),
            'items' => count($items),
            'done' => $done,
            'partial' => $partial,
            'missing' => count($items) - $done - $partial,
        ];
    }

    /**
     * How many inventory items a test covers (`parity/coverage.json`) and the gaps by kind.
     *
     * @return array<string, mixed>
     */
    private function coverage(ScoreInputs $inputs): array
    {
        $applicable = array_filter($inputs->coverage, is_array(...));
        $covered = count(array_filter($applicable));
        $gaps = array_map(count(...), $inputs->gaps);
        ksort($gaps, SORT_STRING);

        return [
            ...self::share($covered, count($applicable)),
            'items' => count($inputs->coverage),
            'covered' => $covered,
            'not_applicable' => count($inputs->coverage) - count($applicable),
            'gaps' => array_sum($gaps),
            'gaps_by_kind' => (object) $gaps,
        ];
    }

    /**
     * @param  array<string, true>  $passing
     * @return array<string, mixed>
     */
    private function baseline(ScoreInputs $inputs, array $passing): array
    {
        $baseline = array_flip($inputs->baseline->tests);
        $failing = array_filter($inputs->baseline->tests, fn (string $id): bool => ! isset($passing[$id]));
        sort($failing, SORT_STRING);

        return [
            'tests' => count($baseline),
            'regressions' => array_values(array_filter($failing, fn (string $id): bool => ! $inputs->waivers->covers($id))),
            'newly_passing' => array_values(array_filter(
                array_keys($passing),
                fn (string $id): bool => ! isset($baseline[$id]) && $inputs->php->passed($id),
            )),
            'waived' => (object) $inputs->waivers->reasons,
            'stale_waivers' => array_values(array_filter(
                array_keys($inputs->waivers->reasons),
                fn (string $id): bool => isset($passing[$id]) || ! isset($baseline[$id]),
            )),
        ];
    }

    /**
     * Tests failing on PHP itself: PHP bugs, to fix on `main`.
     *
     * @return list<string>
     */
    private function phpFailures(ScoreInputs $inputs): array
    {
        return array_values(array_filter(
            array_column($inputs->tests, 'id'),
            fn (string $id): bool => $inputs->php->outcome($id) === TestOutcome::Failed,
        ));
    }

    /**
     * In-process tests nothing replaces in Rust yet.
     *
     * @return list<array{id: string, file: string}>
     */
    private function withoutPort(ScoreInputs $inputs): array
    {
        return array_values(array_filter(
            $inputs->tests,
            fn (array $test): bool => $test['class'] === Portability::InProcess->value && $test['rust_port'] === null,
        ));
    }

    /**
     * How many of these tests each file has.
     *
     * @param  list<array{id: string, file: string}>  $tests
     * @return array{count: int, by_file: object}
     */
    private function byFile(array $tests): array
    {
        $files = array_count_values(array_column($tests, 'file'));
        ksort($files, SORT_STRING);

        return ['count' => count($tests), 'by_file' => (object) $files];
    }

    /**
     * @param  list<array{id: string}>  $tests
     * @return list<string>
     */
    private static function sortedIds(array $tests): array
    {
        $ids = array_column($tests, 'id');
        sort($ids, SORT_STRING);

        return $ids;
    }

    /**
     * Test IDs a Pest run reports that `parity/tests.json` doesn't have: the catalog is stale.
     *
     * @return list<string>
     */
    private function unknownTests(ScoreInputs $inputs): array
    {
        $unknown = array_diff([...$inputs->php->ids(), ...$inputs->rust->ids()], array_column($inputs->tests, 'id'));
        $unknown = array_values(array_unique($unknown));
        sort($unknown, SORT_STRING);

        return $unknown;
    }

    /**
     * @return array{percent: float|null}
     */
    private static function share(float|int $part, int $whole): array
    {
        return ['percent' => $whole === 0 ? null : round(100 * $part / $whole, 1)];
    }
}
