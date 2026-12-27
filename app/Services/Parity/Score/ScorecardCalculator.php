<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\Tests\Portability;

/**
 * Works out the scorecard from its inputs (plan §2.5):
 *
 * - behaviour parity: tests passing against Rust (a portable test in the rust-mode Pest
 *   run, an in-process one through its Rust port in `cargo test`, or through the test its
 *   `covered_by` names, counted apart) among those passing on PHP;
 *   a portable test that passed without reaching a route Rust implements is vacuous, and
 *   doesn't count;
 * - inventory: done items (a partial one counts half) among all, by kind and by domain;
 * - schema: identical tables, against the floor of the baseline;
 * - the baseline: regressions (baseline tests not passing now and not waived), newly
 *   passing tests (against Rust and on PHP, the oracle: only those may join the baseline),
 *   waivers and the ones no longer needed;
 * - apart: vacuous tests, tests failing on PHP itself, in-process tests nothing replaces in Rust,
 *   gaps, and what is out of scope ({@see OutOfScope}), which no other figure counts.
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
            'out_of_scope' => [
                'tests' => count($inputs->excludedTests),
                'items' => $inputs->excludedItems,
                'reasons' => (object) ($inputs->outOfScope->tests + $inputs->outOfScope->inventory),
            ],
            'vacuous' => [...$this->byFile($vacuous), 'tests' => self::sortedIds($vacuous)],
            'php_failures' => $phpFailures,
            'not_run_on_php' => count($inputs->tests) - count($onPhp) - count($phpFailures),
            'in_process_without_port' => $this->byFile($this->withoutPort($inputs)),
            'failing_proofs' => (object) $this->failingProofs($inputs, $passing),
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
            $passes = match (Proof::of($test)) {
                Proof::Portable => $this->passesAgainstRust($inputs, $test['id']),
                Proof::Ported => $inputs->cargo->passed($test['rust_port']),
                Proof::CoveredBy => $inputs->cargo->passed($test['covered_by']) || $this->passesAgainstRust($inputs, $test['covered_by']),
                null => false,
            };

            if ($passes) {
                $passing[$test['id']] = true;
            }
        }

        ksort($passing, SORT_STRING);

        return $passing;
    }

    /**
     * Whether a Pest test passed in the rust-mode run, and reached a route Rust implements.
     */
    private function passesAgainstRust(ScoreInputs $inputs, string $id): bool
    {
        return $inputs->rust->passed($id) && $inputs->exercised->covers($id);
    }

    /**
     * @param  list<array{id: string, suite: string, class: string, rust_port: string|null, covered_by?: string}>  $onPhp  tests passing on PHP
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
            'by_proof' => Proof::count(array_values(array_filter($onPhp, fn (array $test): bool => isset($passing[$test['id']])))),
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
            ...InventoryShare::of($items),
            'by_kind' => InventoryShare::byGroup($items, fn (array $item): string => $item['kind'], 'kind'),
            'by_domain' => InventoryShare::byGroup($items, fn (array $item): string => InventoryDomain::of($item['source']), 'domain'),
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
            fn (array $test): bool => Proof::of($test) === null,
        ));
    }

    /**
     * In-process tests whose port or covering test didn't pass, or isn't in the run at all (deleted,
     * renamed, misspelt), with the name they give: otherwise they would only be missing from the count.
     *
     * @param  array<string, true>  $passing
     * @return array<string, string> the name by test ID
     */
    private function failingProofs(ScoreInputs $inputs, array $passing): array
    {
        $failing = [];

        foreach ($inputs->tests as $test) {
            $name = $test['rust_port'] ?? $test['covered_by'] ?? null;

            if ($name !== null && $test['class'] === Portability::InProcess->value && ! isset($passing[$test['id']])) {
                $failing[$test['id']] = $name;
            }
        }

        return $failing;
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
        $unknown = array_diff([...$inputs->php->ids(), ...$inputs->rust->ids()], array_column($inputs->tests, 'id'), $inputs->excludedTests);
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
