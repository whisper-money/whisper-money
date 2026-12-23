<?php

namespace App\Services\Forecast;

use App\Enums\ForecastConfidence;
use App\Enums\ForecastFrequency;
use App\Enums\ForecastItemKind;
use App\Enums\ForecastItemSource;
use App\Models\ForecastItem;
use App\Models\ForecastItemOverride;
use App\Models\ForecastItemVersion;
use App\Models\User;
use App\Services\Forecast\Data\ExpandableItem;
use App\Services\Forecast\Data\ForecastItemEdit;
use App\Services\Forecast\Data\NewForecastLine;
use Illuminate\Database\Eloquent\Collection;
use Illuminate\Support\Facades\DB;

/**
 * Every change the user makes to their forecast lines. A line's amount
 * lives in its versions, so "from this month on" adds a version, and "only
 * this month" stores an override of that one occurrence; nothing already
 * planned before the change moves. A new schedule (another repetition or
 * day) from a month on rewrites the line in place when nothing of it was
 * paid or left to come before that month, and otherwise ends the line the
 * day before and carries on as a new one, so the months before keep theirs.
 *
 * "From this month on" with a new amount replaces every later version too:
 * the months after it take the amount the user just typed.
 *
 * Callers check the user may make the change (ForecastEditWindow).
 */
class ForecastItemWriter
{
    /**
     * How far from its amount a payment may stray and still pay a line the
     * user typed in, as a share of the amount ("±5 %").
     */
    private const DEFAULT_TOLERANCE = 0.05;

    public function __construct(
        private readonly OccurrenceExpander $expander,
    ) {}

    public function create(User $user, string $spaceId, NewForecastLine $line): ForecastItem
    {
        return DB::transaction(function () use ($user, $spaceId, $line): ForecastItem {
            $item = ForecastItem::query()->create($this->attributes($user, $spaceId, $line));
            $item->versions()->create(['effective_from' => $line->anchorDate, 'amount' => $line->amount]);

            return $item;
        });
    }

    /**
     * The line as it would be stored, without storing it: what the forecast
     * is worked out with while the user simulates it.
     */
    public function draft(User $user, string $spaceId, NewForecastLine $line): ForecastItem
    {
        $item = new ForecastItem($this->attributes($user, $spaceId, $line));
        $item->id = ForecastItem::SIMULATED_ID;
        $item->simulated = true;
        $item->setRelation('versions', new Collection([new ForecastItemVersion(['effective_from' => $line->anchorDate, 'amount' => $line->amount])]));
        $item->setRelation('overrides', new Collection);

        return $item;
    }

    /**
     * @return array<string, mixed>
     */
    private function attributes(User $user, string $spaceId, NewForecastLine $line): array
    {
        return [
            'user_id' => $user->id,
            'space_id' => $spaceId,
            'account_id' => $line->accountId,
            'destination_account_id' => $line->destinationAccountId,
            'destination_external' => $line->destinationAccountId === null && $line->destinationExternal,
            'category_id' => $line->categoryId,
            'name' => $line->name,
            'kind' => $line->frequency === ForecastFrequency::Once ? ForecastItemKind::OneOff : ForecastItemKind::Recurring,
            'frequency' => $line->frequency,
            'anchor_date' => $line->anchorDate,
            'ends_on' => $line->endsOn,
            'source' => $line->source,
            'confidence' => ForecastConfidence::High,
            'match_rules_json' => $line->matchRules ?? ($line->isTransfer() ? null : ForecastMatchRules::forName($line->name)),
            'amount_tolerance' => $line->amountTolerance ?? (int) round(abs($line->amount) * self::DEFAULT_TOLERANCE),
            'fingerprint' => $line->fingerprint,
        ];
    }

    /**
     * Stores the change: "only this month" stores an override of that
     * occurrence; "from this month on" changes the line, and may carry it on
     * as a new one, which is returned.
     */
    public function change(User $user, ForecastItem $item, ForecastItemEdit $edit): ForecastItem
    {
        return DB::transaction(function () use ($user, $item, $edit): ForecastItem {
            $item->load(['versions', 'overrides']);
            $successor = $this->applyEdit($user, $item, $edit);
            $this->store($item);

            if ($successor !== null) {
                $this->store($successor);
            }

            return $successor ?? $item;
        });
    }

    /**
     * The line as the change would leave it, without storing anything: what
     * the forecast is worked out with while the user simulates the change.
     * The line keeps its id, so what was paid of it still counts; a new line
     * it carries on as takes ForecastItem::SIMULATED_ID.
     *
     * @return list<ForecastItem>
     */
    public function preview(User $user, ForecastItem $item, ForecastItemEdit $edit): array
    {
        $item->loadMissing(['versions', 'overrides']);
        $successor = $this->applyEdit($user, $item, $edit);
        $item->simulated = true;

        if ($successor === null) {
            return [$item];
        }

        $successor->id = ForecastItem::SIMULATED_ID;
        $successor->simulated = true;

        return [$item, $successor];
    }

    /**
     * "Stop forecasting it": the line is archived, so it stops counting and
     * stops being matched, and its history stays.
     */
    public function archive(ForecastItem $item): void
    {
        $item->forceFill(['archived_at' => now()])->save();
    }

    /**
     * Applies the change to the line and its loaded `versions` and
     * `overrides`, in memory. Returns the new line the change carries it on
     * as, unsaved, when it does.
     */
    private function applyEdit(User $user, ForecastItem $item, ForecastItemEdit $edit): ?ForecastItem
    {
        if (! $edit->fromHere) {
            $this->overrideOccurrence($item, $edit->occurrenceDate, $edit->amount, $edit->movedTo());

            return null;
        }

        $anchor = $edit->day === null ? $edit->occurrenceDate : ForecastCalendar::onDay($edit->occurrenceDate, $edit->day);
        $frequency = $edit->frequency ?? $item->frequency;
        $successor = null;

        if ($frequency !== $item->frequency || $anchor !== $edit->occurrenceDate) {
            $successor = $this->reschedule($user, $item, $edit->occurrenceDate, $anchor, $frequency);
        }

        if ($edit->amount !== null) {
            $this->changeAmountFrom($successor ?? $item, $anchor, $edit->amount);
        }

        return $successor;
    }

    /**
     * "Only this month": another amount, or another day, for one occurrence.
     */
    private function overrideOccurrence(ForecastItem $item, string $occurrenceDate, ?int $amount, ?string $movedTo): void
    {
        $override = $item->overrides->first(fn (ForecastItemOverride $override): bool => $override->occurrence_date->toDateString() === $occurrenceDate);

        if ($override === null) {
            $override = new ForecastItemOverride(['occurrence_date' => $occurrenceDate]);
            $item->overrides->push($override);
        }

        $override->fill([
            'amount' => $amount ?? $override->amount,
            'moved_to' => $movedTo === $occurrenceDate ? null : ($movedTo ?? $override->moved_to),
            'skipped' => false,
        ]);
    }

    /**
     * The amount from `$anchor` on: every later version goes, so the months
     * after it take this one.
     */
    private function changeAmountFrom(ForecastItem $item, string $anchor, int $amount): void
    {
        $item->setRelation('versions', $item->versions->reject(fn (ForecastItemVersion $version): bool => $version->effective_from->toDateString() > $anchor)->values());

        if ($amount === self::amountOn($item, $anchor)) {
            return;
        }

        $version = $item->versions->first(fn (ForecastItemVersion $version): bool => $version->effective_from->toDateString() === $anchor);

        if ($version === null) {
            $item->versions->push(new ForecastItemVersion(['effective_from' => $anchor, 'amount' => $amount]));
        } else {
            $version->amount = $amount;
        }
    }

    /**
     * Another repetition or day from `$occurrenceDate` on. Returns the new
     * line the change carries the line on as, when something of it before
     * that date must stay.
     */
    private function reschedule(User $user, ForecastItem $item, string $occurrenceDate, string $anchor, ForecastFrequency $frequency): ?ForecastItem
    {
        $kind = $frequency === ForecastFrequency::Once ? ForecastItemKind::OneOff : ForecastItemKind::Recurring;
        $hasOccurrencesBefore = $this->hasOccurrencesBefore($user, $item, $occurrenceDate);
        $item->setRelation('overrides', $item->overrides->filter(fn (ForecastItemOverride $override): bool => $override->occurrence_date->toDateString() < $occurrenceDate)->values());

        if (! $hasOccurrencesBefore) {
            $item->forceFill(['anchor_date' => $anchor, 'frequency' => $frequency, 'kind' => $kind]);

            return null;
        }

        $successor = $item->replicate(['archived_at']);
        $successor->forceFill(['anchor_date' => $anchor, 'frequency' => $frequency, 'kind' => $kind, 'source' => ForecastItemSource::Manual]);
        $successor->setRelation('versions', new Collection([new ForecastItemVersion(['effective_from' => $anchor, 'amount' => self::amountOn($item, $occurrenceDate)])]));
        $successor->setRelation('overrides', new Collection);

        $item->forceFill(['ends_on' => ForecastCalendar::previousDay($occurrenceDate)]);

        return $successor;
    }

    /**
     * Stores the line as changed in memory: itself, and the versions and
     * overrides it holds, deleting the ones it no longer does.
     */
    private function store(ForecastItem $item): void
    {
        $item->save();

        foreach (['versions', 'overrides'] as $relation) {
            $kept = $item->getRelation($relation);
            $item->{$relation}()->whereNotIn('id', array_filter($kept->modelKeys()))->delete();
            $kept->each(fn ($model) => $item->{$relation}()->save($model));
        }
    }

    /**
     * Whether the line has something before `$date` the new schedule must
     * not take away: a payment matched to it, or an occurrence still to come
     * since the month in progress started.
     */
    private function hasOccurrencesBefore(User $user, ForecastItem $item, string $date): bool
    {
        $from = ForecastCalendar::monthStart($user->localToday()->toDateString());

        if ($item->matches()->where('occurrence_date', '<', $date)->exists()) {
            return true;
        }

        return $from < $date
            && $this->expander->expand([ExpandableItem::fromModel($item)], $from, ForecastCalendar::previousDay($date)) !== [];
    }

    /**
     * The amount of the version in force on the date, else the first one.
     */
    public static function amountOn(ForecastItem $item, string $date): ?int
    {
        $versions = $item->versions->sortBy(fn ($version): string => $version->effective_from->toDateString());

        return $versions->filter(fn ($version): bool => $version->effective_from->toDateString() <= $date)->last()->amount
            ?? $versions->first()?->amount;
    }
}
