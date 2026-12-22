<?php

namespace App\Services\Parity\Score;

use App\Services\Parity\Markdown;

/**
 * `parity/SCORECARD.md`: the scorecard as a PR comment. Headline numbers first,
 * then what needs attention (regressions, newly passing tests), then the
 * breakdowns, folded. Long lists are cut so the comment stays within GitHub's size limit.
 */
final class ScorecardMarkdown
{
    /**
     * First line of the document, so a CI step can find its own sticky comment.
     *
     * @api Consumed by the CI parity job (T10b) to find the comment to update.
     */
    public const string MARKER = '<!-- parity-scorecard -->';

    private const int LIST_LIMIT = 50;

    private const int FILE_LIMIT = 20;

    public function render(Scorecard $scorecard): string
    {
        $data = $scorecard->data;

        return implode("\n", [
            self::MARKER,
            '## Parity scorecard',
            '',
            ...$this->headline($data),
            ...$this->attention($data['baseline'], $data['vacuous']['tests']),
            ...$this->section('Behaviour by suite', ['Suite', 'Passing on PHP', 'Passing on Rust', '%'], array_map(
                fn (array $row): array => [$row['suite'], Markdown::number($row['php_passing']), Markdown::number($row['passing']), Markdown::percent($row['percent'])],
                $data['behaviour']['by_suite'],
            )),
            ...$this->section('Inventory by kind', ['Kind', 'Items', 'Done', 'Partial', '%'], $this->inventoryRows($data['inventory']['by_kind'], 'kind')),
            ...$this->section('Inventory by domain', ['Domain', 'Items', 'Done', 'Partial', '%'], $this->inventoryRows($data['inventory']['by_domain'], 'domain')),
            ...$this->section('Gaps: inventory items no test covers', ['Kind', 'Items'], array_map(
                fn (string $kind, int $count): array => [$kind, Markdown::number($count)],
                array_keys((array) $data['coverage']['gaps_by_kind']),
                (array) $data['coverage']['gaps_by_kind'],
            ), 'See `parity/gaps.json` for the items.'),
            ...$this->listSection('Out of scope', $this->reasons($data['out_of_scope']['reasons'])),
            ...$this->listSection('Waivers', $this->reasons($data['baseline']['waived'])),
            ...$this->listSection('Waivers no longer needed (the test passes again, or is not in the baseline)', array_map(self::code(...), $data['baseline']['stale_waivers'])),
            ...$this->listSection('Tests failing on PHP itself (fix them on `main`)', array_map(self::code(...), $data['php_failures'])),
            ...$this->byFile(
                'Vacuous tests: passing against Rust without reaching a Rust route',
                $data['vacuous'],
                'Rust answered every request of theirs from its fallback (a route it lacks) or not at all, so they don\'t count as passing nor join the baseline. The files with the most of them first.',
            ),
            ...$this->listSection('Vacuous tests', array_map(self::code(...), $data['vacuous']['tests'])),
            ...$this->byFile(
                'In-process tests without a Rust port or a covering test',
                $data['in_process_without_port'],
                'They don\'t run against Rust: port them to `cargo test` (`rust_port`) or name the test that already covers them (`covered_by`) in `parity/classification-overrides.json`. The files with the most of them first.',
            ),
            ...$this->listSection('In-process tests not counted: the test their `rust_port` or `covered_by` names is missing from the run or did not pass', array_map(
                fn (string $id, string $name): string => self::code($id).': '.self::code($name),
                array_keys((array) $data['failing_proofs']),
                (array) $data['failing_proofs'],
            )),
            ...$this->listSection('Tests the runs report but `parity/tests.json` lacks (run `php artisan parity:classify`)', array_map(self::code(...), $data['unknown_tests'])),
        ])."\n";
    }

    /**
     * @param  array<string, mixed>  $data
     * @return list<string>
     */
    private function headline(array $data): array
    {
        $behaviour = $data['behaviour'];
        $inventory = $data['inventory'];
        $schema = $data['schema'];
        $coverage = $data['coverage'];
        $baseline = $data['baseline'];

        return [
            ...Markdown::table(['Metric', 'Score', 'Detail'], [
                ['Behaviour parity', '**'.Markdown::percent($behaviour['percent']).'**', Markdown::number($behaviour['passing']).' of '.Markdown::number($behaviour['php_passing']).' tests passing on PHP pass against Rust'],
                ['– run against Rust', Markdown::number($behaviour['by_proof']['portable']).' tests', 'portable: the PHP test itself passes over HTTP'],
                ['– ported', Markdown::number($behaviour['by_proof']['ported']).' tests', 'in-process: a 1:1 `cargo test` port passes (`rust_port`)'],
                ['– covered by a cross-check', Markdown::number($behaviour['by_proof']['covered_by']).' tests', 'in-process: a cross-check or another test that exercises the same behaviour passes (`covered_by`)'],
                ['Inventory', '**'.Markdown::percent($inventory['percent']).'**', Markdown::number($inventory['done']).' done and '.Markdown::number($inventory['partial']).' partial of '.Markdown::number($inventory['items']).' items'],
                ['Schema', '**'.Markdown::percent($schema['percent']).'**', Markdown::number($schema['identical']).' of '.Markdown::number($schema['tables']).' tables identical (floor '.Markdown::percent($schema['floor']).')'],
                ['Coverage', Markdown::percent($coverage['percent']), Markdown::number($coverage['gaps']).' inventory items no test covers'],
                ['Baseline', Markdown::number($baseline['tests']).' tests', count($baseline['regressions']).' regressions, '.count((array) $baseline['waived']).' waived'],
                ['Vacuous', Markdown::number($data['vacuous']['count']).' tests', 'pass against Rust without reaching a Rust route: not counted'],
                ['Out of scope', Markdown::number($data['out_of_scope']['tests']).' tests, '.Markdown::number($data['out_of_scope']['items']).' items', 'not in any figure above; reasons in `parity/out-of-scope.json`'],
            ]),
            '',
        ];
    }

    /**
     * @param  array<string, mixed>  $baseline
     * @param  list<string>  $vacuous
     * @return list<string>
     */
    private function attention(array $baseline, array $vacuous): array
    {
        $vacuous = array_flip($vacuous);
        $lines = [];

        if ($baseline['regressions'] !== []) {
            $lines = [
                '### :x: Regressions ('.count($baseline['regressions']).')',
                '',
                'These baseline tests no longer pass against Rust. Fix them, or waive them with a reason in `parity/waivers.json`. A *vacuous* one passed, but none of its requests reached a Rust route (or the run recorded none for it).',
                '',
                ...self::bullets(array_map(
                    fn (string $id): string => self::code($id).(isset($vacuous[$id]) ? ' (vacuous)' : ''),
                    $baseline['regressions'],
                )),
                '',
            ];
        }

        if ($baseline['newly_passing'] !== []) {
            $lines = [
                ...$lines,
                '### :tada: Newly passing ('.count($baseline['newly_passing']).')',
                '',
                'Run `php artisan parity:score --update-baseline` and commit `parity/baseline.json` to lock them in.',
                '',
                ...self::bullets(array_map(self::code(...), $baseline['newly_passing'])),
                '',
            ];
        }

        return $lines;
    }

    /**
     * A folded table of tests by file, the files with the most first.
     *
     * @param  array{count: int, by_file: object}  $tests
     * @return list<string>
     */
    private function byFile(string $title, array $tests, string $note): array
    {
        $files = (array) $tests['by_file'];
        arsort($files);

        return $this->section(
            $title.' ('.Markdown::number($tests['count']).')',
            ['File', 'Tests'],
            array_map(fn (string $file, int $count): array => [self::code($file), Markdown::number($count)], array_keys($files), $files),
            $note,
            self::FILE_LIMIT,
        );
    }

    /**
     * @param  object  $reasons  reasons by what they are about
     * @return list<string>
     */
    private function reasons(object $reasons): array
    {
        return array_map(
            fn (string $name, string $reason): string => self::code($name).': '.preg_replace('/\s+/', ' ', $reason),
            array_keys((array) $reasons),
            (array) $reasons,
        );
    }

    /**
     * @param  list<array<string, mixed>>  $rows
     * @return list<list<string>>
     */
    private function inventoryRows(array $rows, string $label): array
    {
        return array_map(fn (array $row): array => [
            $row[$label], Markdown::number($row['items']), Markdown::number($row['done']), Markdown::number($row['partial']), Markdown::percent($row['percent']),
        ], $rows);
    }

    /**
     * A folded table; nothing when it has no rows.
     *
     * @param  list<string>  $header
     * @param  list<list<string>>  $rows
     * @return list<string>
     */
    private function section(string $title, array $header, array $rows, ?string $note = null, int $limit = PHP_INT_MAX): array
    {
        if ($rows === []) {
            return [];
        }

        $more = count($rows) - $limit;

        return [
            "<details><summary>{$title}</summary>",
            '',
            ...($note === null ? [] : [$note, '']),
            ...Markdown::table($header, array_slice($rows, 0, $limit)),
            ...($more > 0 ? ['', '…and '.Markdown::number($more).' more.'] : []),
            '',
            '</details>',
            '',
        ];
    }

    /**
     * A folded list; nothing when it is empty.
     *
     * @param  list<string>  $items
     * @return list<string>
     */
    private function listSection(string $title, array $items): array
    {
        if ($items === []) {
            return [];
        }

        return ["<details><summary>{$title}: ".count($items).'</summary>', '', ...self::bullets($items), '', '</details>', ''];
    }

    /**
     * @param  list<string>  $items
     * @return list<string>
     */
    private static function bullets(array $items): array
    {
        $more = count($items) - self::LIST_LIMIT;
        $bullets = array_map(fn (string $item): string => "- {$item}", array_slice($items, 0, self::LIST_LIMIT));

        return $more > 0 ? [...$bullets, '- …and '.Markdown::number($more).' more (see `parity/scorecard.json`).'] : $bullets;
    }

    /**
     * Inline code that survives backticks inside the text.
     */
    private static function code(string $text): string
    {
        return str_contains($text, '`') ? "`` {$text} ``" : "`{$text}`";
    }
}
