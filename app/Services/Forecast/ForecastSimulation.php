<?php

namespace App\Services\Forecast;

use App\Models\ForecastItem;
use App\Models\User;
use App\Services\Forecast\Data\ExpandableItem;
use App\Services\Forecast\Data\ForecastItemEdit;
use App\Services\Forecast\Data\NewForecastLine;
use Illuminate\Contracts\Session\Session;
use Illuminate\Support\Arr;

/**
 * What the user is simulating on the forecast page, which the page works
 * the forecast out with until they keep it in their plan or discard it:
 * a new charge, income or transfer they are thinking of, or a change to a
 * line they already have ("what if I put in 1,000 instead of 500?"). It is
 * never stored with the forecast: it lives in the session, one per space,
 * so it follows the user from one account to another and across horizons,
 * and ends with the session. Simulating one thing replaces what was
 * simulated before.
 *
 * It holds the fields of the sheet as they were validated: those of the
 * "add" sheet (StoreForecastItemRequest) for a new line, or those of the
 * line sheet (UpdateForecastItemRequest) and the line's `item_id` for a
 * change, so the sheet can open on them again.
 */
class ForecastSimulation
{
    public function __construct(
        private readonly Session $session,
        private readonly ForecastItemWriter $writer,
        private readonly ForecastAccounts $accounts,
    ) {}

    /**
     * @param  array<string, mixed>  $fields
     */
    public function put(User $user, string $spaceId, array $fields): void
    {
        $this->session->put($this->key($user, $spaceId), $fields);
    }

    /**
     * @param  array<string, mixed>  $fields  The fields of UpdateForecastItemRequest.
     */
    public function putChange(User $user, string $spaceId, ForecastItem $item, array $fields): void
    {
        $this->put($user, $spaceId, [...$fields, 'item_id' => $item->id]);
    }

    /**
     * The fields of what is being simulated, if anything.
     *
     * @return array<string, mixed>|null
     */
    public function fields(User $user, string $spaceId): ?array
    {
        $fields = $this->session->get($this->key($user, $spaceId));

        return is_array($fields) ? $fields : null;
    }

    /**
     * What the page is worked out with: the lines as the simulation leaves
     * them (the new line, or the line changed and the one it may carry on
     * as), and what the page says about it: the fields of a new line, or
     * the change. Null when nothing is simulated, or when the line changed
     * is no longer one the user forecasts, which ends the simulation.
     *
     * @return array{items: list<ForecastItem>, fields: array<string, mixed>|null, change: array<string, mixed>|null}|null
     */
    public function current(User $user, string $spaceId): ?array
    {
        $fields = $this->fields($user, $spaceId);

        if ($fields === null || ! isset($fields['item_id'])) {
            return $fields === null ? null : [
                'items' => [$this->writer->draft($user, $spaceId, NewForecastLine::fromInput($fields))],
                'fields' => $fields,
                'change' => null,
            ];
        }

        $item = $this->changedItem($user, $spaceId);

        if ($item === null) {
            return null;
        }

        $edit = Arr::except($fields, 'item_id');
        // Described before the preview changes the line in memory.
        $change = $this->describeChange($item, $edit);

        return ['items' => $this->writer->preview($user, $item, ForecastItemEdit::fromInput($item, $edit)), 'fields' => null, 'change' => $change];
    }

    /**
     * The line the simulation changes, while the user still forecasts it: in
     * the space, not archived, on an account the forecast includes. Null
     * otherwise, and the simulation ends.
     */
    public function changedItem(User $user, string $spaceId): ?ForecastItem
    {
        $id = $this->fields($user, $spaceId)['item_id'] ?? null;
        $item = $id === null ? null : ForecastItem::query()
            ->where('user_id', $user->id)
            ->forSpace($spaceId)
            ->notArchived()
            ->whereIn('account_id', $this->accounts->included($user, $spaceId)->modelKeys())
            ->with(['versions', 'overrides'])
            ->find($id);

        if ($item === null) {
            $this->forget($user, $spaceId);
        }

        return $item;
    }

    public function forget(User $user, string $spaceId): void
    {
        $this->session->forget($this->key($user, $spaceId));
    }

    /**
     * The change as the bar tells it and the line sheet opens on it again:
     * the line as it is stored (`definition`), the amount its occurrence has
     * without the change, and the fields of the change.
     *
     * @param  array<string, mixed>  $edit
     * @return array<string, mixed>
     */
    private function describeChange(ForecastItem $item, array $edit): array
    {
        $date = (string) $edit['occurrence_date'];
        $override = $item->overrides->first(fn ($override): bool => $override->occurrence_date->toDateString() === $date);

        return [
            'itemId' => $item->id,
            'name' => $item->name,
            'accountId' => $item->account_id,
            'before' => abs($override->amount ?? ForecastItemWriter::amountOn($item, $date) ?? 0),
            'definition' => ExpandableItem::fromModel($item)->toArray(),
            'fields' => $edit,
        ];
    }

    private function key(User $user, string $spaceId): string
    {
        return "forecast.simulation.{$user->id}.{$spaceId}";
    }
}
