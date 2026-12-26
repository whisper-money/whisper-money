<?php

namespace App\Services\Parity\Progress;

use App\Services\Parity\Markdown;

/**
 * The README's "Rust migration progress" block: the overall % and what it is made of,
 * then the inventory by kind and, while any are left, the domains with the most to port, folded.
 * Deterministic: the same committed files always give the same text.
 */
final class ProgressMarkdown
{
    private const int BAR_WIDTH = 20;

    private const int DOMAIN_LIMIT = 10;

    /**
     * The block, without the markers around it.
     */
    public function render(MigrationProgress $progress): string
    {
        $behaviour = $progress->behaviour;
        $inventory = $progress->inventory;
        $weights = array_map(fn (float $weight): string => round($weight * 100).' %', MigrationProgress::WEIGHTS);

        return implode("\n", [
            '<!-- Written by `php artisan parity:progress` from parity/tests.json, parity/inventory.json, parity/baseline.json and parity/out-of-scope.json: don\'t edit it by hand. -->',
            '',
            '**'.self::bar($progress->overall())." complete**: the weighted average of behaviour parity ({$weights['behaviour']}), inventory ({$weights['inventory']}) and schema ({$weights['schema']}).",
            '',
            ...Markdown::table(['Measure', 'Progress', 'What it counts'], [
                ['Behaviour parity', self::bar($behaviour['percent']), Markdown::number($behaviour['passing']).' of the '.Markdown::number($behaviour['tests']).' tests in scope (`parity/tests.json`) are in the baseline: '.Markdown::number($behaviour['by_proof']['portable']).' pass against Rust, '.Markdown::number($behaviour['by_proof']['ported']).' are ported to `cargo test`, '.Markdown::number($behaviour['by_proof']['covered_by']).' are covered by a cross-check or another test'],
                ['Inventory', self::bar($inventory['percent']), Markdown::number($inventory['done']).' done, '.Markdown::number($inventory['partial']).' partial and '.Markdown::number($inventory['missing']).' missing of the '.Markdown::number($inventory['items']).' items in scope (`parity/inventory.json`; partial counts half)'],
                ['Schema', self::bar($progress->schema), 'tables identical to PHP\'s, the floor in `parity/baseline.json`'],
                ['Out of scope', 'not counted', Markdown::number($progress->outOfScope['tests']).' tests and '.Markdown::number($progress->outOfScope['items']).' inventory items that go away with PHP or run once before the cutover, listed with a reason in `parity/out-of-scope.json`'],
            ]),
            '',
            ...self::folded('Inventory by kind', Markdown::table(['Kind', 'Items', 'Done', 'Partial', 'Missing', '%'], array_map(
                fn (array $row): array => [$row['kind'], ...self::counts($row)],
                $progress->byKind,
            ))),
            ...self::whatsLeft($progress->domainsLeft(self::DOMAIN_LIMIT)),
        ]);
    }

    /**
     * The domains with items left to port, or nothing once every item is done.
     *
     * @param  list<array<string, mixed>>  $domains
     * @return list<string>
     */
    private static function whatsLeft(array $domains): array
    {
        if ($domains === []) {
            return [];
        }

        return self::folded('What\'s left: the '.self::DOMAIN_LIMIT.' domains with the most items left to port', Markdown::table(['Domain', 'Items', 'Done', 'Partial', 'Missing', '%'], array_map(
            fn (array $row): array => [$row['domain'], ...self::counts($row)],
            $domains,
        )));
    }

    /**
     * A text progress bar and the %, e.g. `▓▓▓░░░░░░░` 32.0 %.
     */
    private static function bar(?float $percent): string
    {
        $filled = (int) round(min(max($percent ?? 0.0, 0.0), 100.0) / 100 * self::BAR_WIDTH);

        return '`'.str_repeat('▓', $filled).str_repeat('░', self::BAR_WIDTH - $filled).'` '.Markdown::percent($percent);
    }

    /**
     * @param  array<string, mixed>  $row
     * @return list<string>
     */
    private static function counts(array $row): array
    {
        return [
            Markdown::number($row['items']), Markdown::number($row['done']), Markdown::number($row['partial']),
            Markdown::number($row['missing']), Markdown::percent($row['percent']),
        ];
    }

    /**
     * @param  list<string>  $table
     * @return list<string>
     */
    private static function folded(string $title, array $table): array
    {
        return ["<details><summary>{$title}</summary>", '', ...$table, '', '</details>', ''];
    }
}
