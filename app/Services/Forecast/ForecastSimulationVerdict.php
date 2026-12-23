<?php

namespace App\Services\Forecast;

use App\Enums\ForecastAlertLevel;
use App\Models\ForecastItem;
use App\Services\Forecast\Data\ForecastContext;

/**
 * Whether the line being simulated improves or worsens the user's money,
 * read from the forecast without it and with it over the months shown. The
 * signals, by priority:
 *
 * 1. The warnings: it takes an account under its minimum (or further under
 *    it), which worsens it whatever else it does, or lifts one out of it.
 * 2. The lowest point of the accounts it moves that have a minimum, and how
 *    many months they spend under it.
 * 3. The total of every account at the end of the months shown. A charge
 *    or an income moves it; a transfer between the user's accounts only
 *    moves it through the growth of the account it reaches, so one that
 *    brings no growth is neutral, and the lowest point it leaves behind is
 *    what to watch.
 */
class ForecastSimulationVerdict
{
    public function __construct(
        private readonly ForecastAllAccountsPresenter $allAccounts,
        private readonly ForecastAlertEvaluator $alerts,
    ) {}

    /**
     * @return array{level: 'improves'|'worsens'|'neutral', reason: 'alert'|'lowest'|'growth'|'netWorth'|'none', alert: array{effect: 'fixes'|'creates'|'worsens'|'eases'|'unchanged'|'none', accountId: string|null, accountName: string|null, month: string|null}, lowest: array{accountId: string, accountName: string, currencyCode: string, before: int, after: int, monthsBelowBefore: int, monthsBelowAfter: int}|null, netWorth: array{month: string, before: int, after: int, currencyCode: string}}
     */
    public function judge(ForecastContext $without, ForecastContext $with, ForecastItem $simulated): array
    {
        $moved = array_values(array_filter(
            [$simulated->account_id, $simulated->destination_account_id],
            fn (?string $id): bool => $id !== null && isset($with->projected[$id]),
        ));
        $alert = $this->alertEffect($without, $with, $moved);
        $lowest = $this->lowestPoint($without, $with, $moved);
        $netWorth = $this->netWorth($without, $with);
        $isInternal = in_array((string) $simulated->destination_account_id, $moved, true);

        return [
            ...$this->verdict($alert['effect'], $lowest, $netWorth['after'] - $netWorth['before'], $isInternal),
            'alert' => $alert,
            'lowest' => $lowest,
            'netWorth' => $netWorth,
        ];
    }

    /**
     * @param  array{monthsBelowBefore: int, monthsBelowAfter: int, before: int, after: int}|null  $lowest
     * @return array{level: 'improves'|'worsens'|'neutral', reason: 'alert'|'lowest'|'growth'|'netWorth'|'none'}
     */
    private function verdict(string $alertEffect, ?array $lowest, int $netWorthChange, bool $isInternal): array
    {
        $byAlert = ['creates' => 'worsens', 'worsens' => 'worsens', 'fixes' => 'improves', 'eases' => 'improves'];

        if (isset($byAlert[$alertEffect])) {
            return ['level' => $byAlert[$alertEffect], 'reason' => 'alert'];
        }

        if ($lowest !== null && $lowest['monthsBelowAfter'] < $lowest['monthsBelowBefore']) {
            return ['level' => 'improves', 'reason' => 'lowest'];
        }

        if ($netWorthChange !== 0) {
            return ['level' => $netWorthChange > 0 ? 'improves' : 'worsens', 'reason' => $isInternal ? 'growth' : 'netWorth'];
        }

        return ['level' => 'neutral', 'reason' => $lowest !== null && $lowest['after'] < $lowest['before'] ? 'lowest' : 'none'];
    }

    /**
     * What the line does to the warnings: the worst it does to an account
     * it moves, else whether a warning stays somewhere on the forecast.
     *
     * @param  list<string>  $moved
     * @return array{effect: 'fixes'|'creates'|'worsens'|'eases'|'unchanged'|'none', accountId: string|null, accountName: string|null, month: string|null}
     */
    private function alertEffect(ForecastContext $without, ForecastContext $with, array $moved): array
    {
        $found = [];

        foreach ($moved as $id) {
            $effect = $this->effectOn($without, $with, $id);

            if ($effect !== null) {
                $found[$effect] ??= [
                    'effect' => $effect,
                    'accountId' => $id,
                    'accountName' => $with->included->firstWhere('id', $id)->name,
                    'month' => $this->firstMonthBelow($effect === 'fixes' ? $without : $with, $id),
                ];
            }
        }

        $hasWarning = collect($with->alerts)->contains(fn (array $alert): bool => $this->isStrong($alert));

        return $found['creates'] ?? $found['worsens'] ?? $found['fixes'] ?? $found['eases']
            ?? ['effect' => $hasWarning ? 'unchanged' : 'none', 'accountId' => null, 'accountName' => null, 'month' => null];
    }

    /**
     * What the line does to one account's warning: takes it under its
     * minimum, further under it, out of it, less far under it (fewer months,
     * or a higher lowest point), or nothing worth saying.
     *
     * @return 'creates'|'worsens'|'fixes'|'eases'|null
     */
    private function effectOn(ForecastContext $without, ForecastContext $with, string $id): ?string
    {
        $before = $without->alerts[$id];
        $after = $with->alerts[$id];
        $wasShort = $this->isStrong($before);

        if (! $this->isStrong($after)) {
            return $wasShort ? 'fixes' : null;
        }

        if (! $wasShort) {
            return 'creates';
        }

        $monthsChange = $this->monthsBelow($with, $id) - $this->monthsBelow($without, $id);

        if ($monthsChange > 0 || $after['min'] < $before['min']) {
            return 'worsens';
        }

        return $monthsChange < 0 || $after['min'] > $before['min'] ? 'eases' : null;
    }

    /**
     * The lowest point over the months shown of the account with a minimum
     * the line lowers the most (or raises the least), without it and with it.
     *
     * @param  list<string>  $moved
     * @return array{accountId: string, accountName: string, currencyCode: string, before: int, after: int, monthsBelowBefore: int, monthsBelowAfter: int}|null
     */
    private function lowestPoint(ForecastContext $without, ForecastContext $with, array $moved): ?array
    {
        $points = [];

        foreach ($moved as $id) {
            if ($with->thresholds[$id] === null) {
                continue;
            }

            $account = $with->included->firstWhere('id', $id);
            $points[] = [
                'accountId' => $id,
                'accountName' => $account->name,
                'currencyCode' => $account->currency_code,
                'before' => (int) min(array_column($without->visibleMonths($id), 'min')),
                'after' => (int) min(array_column($with->visibleMonths($id), 'min')),
                'monthsBelowBefore' => $this->monthsBelow($without, $id),
                'monthsBelowAfter' => $this->monthsBelow($with, $id),
            ];
        }

        return collect($points)->sortBy(fn (array $point): int => $point['after'] - $point['before'])->first();
    }

    /**
     * The total of every account at the end of the months shown, in the
     * user's currency.
     *
     * @return array{month: string, before: int, after: int, currencyCode: string}
     */
    private function netWorth(ForecastContext $without, ForecastContext $with): array
    {
        // Empty when no account's currency has a rate today: nothing to compare.
        $before = $this->allAccounts->total($without) ?: [['month' => '', 'close' => 0]];
        $after = $this->allAccounts->total($with) ?: [['month' => '', 'close' => 0]];

        return [
            'month' => (string) end($after)['month'],
            'before' => (int) end($before)['close'],
            'after' => (int) end($after)['close'],
            'currencyCode' => $with->user->currency_code,
        ];
    }

    /**
     * The first month shown the account ends up under its minimum.
     */
    private function firstMonthBelow(ForecastContext $context, string $accountId): ?string
    {
        $month = collect($context->visibleMonths($accountId))
            ->first(fn (array $month): bool => $this->alerts->levelOf($month, $context->thresholds[$accountId]) === ForecastAlertLevel::Strong);

        return $month === null ? null : (string) $month['month'];
    }

    private function monthsBelow(ForecastContext $context, string $accountId): int
    {
        return $this->alerts->strongCount($context->visibleMonths($accountId), $context->thresholds[$accountId]);
    }

    /**
     * @param  array{level: string}  $alert
     */
    private function isStrong(array $alert): bool
    {
        return $alert['level'] === ForecastAlertLevel::Strong->value;
    }
}
