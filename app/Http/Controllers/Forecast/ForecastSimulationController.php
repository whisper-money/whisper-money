<?php

namespace App\Http\Controllers\Forecast;

use App\Http\Controllers\Controller;
use App\Http\Requests\Forecast\StoreForecastItemRequest;
use App\Http\Requests\Forecast\UpdateForecastItemRequest;
use App\Models\ForecastItem;
use App\Services\Forecast\ForecastItemWriter;
use App\Services\Forecast\ForecastSimulation;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Arr;

/**
 * "See it first in the forecast" on the forecast page's sheets: the user
 * describes a line the way they would add it (the add sheet), or a change
 * to one of their lines the way they would save it (the line sheet), and
 * the page shows the forecast with it before they decide.
 * Simulating stores nothing (see ForecastSimulation); keeping it adds the
 * line to their plan or saves the change, and discarding it leaves the
 * forecast as it was. Each answers with the page the user came from.
 */
class ForecastSimulationController extends Controller
{
    public function __construct(
        private readonly ForecastSimulation $simulation,
        private readonly ForecastItemWriter $writer,
    ) {}

    public function store(StoreForecastItemRequest $request): RedirectResponse
    {
        $user = $request->user();

        $this->simulation->put($user, $user->activeSpace()->id, $request->lineFields());

        return back();
    }

    public function storeChange(UpdateForecastItemRequest $request, ForecastItem $item): RedirectResponse
    {
        $user = $request->user();

        $this->simulation->putChange($user, $user->activeSpace()->id, $item, $request->editFields());

        return back();
    }

    /**
     * Keeps what is simulated: adds the line to the plan, or saves the
     * change. Its fields are checked again as if the user saved them now:
     * the session may outlive an account, a category or a month the user
     * could change.
     */
    public function apply(Request $request): RedirectResponse
    {
        $user = $request->user();
        $spaceId = $user->activeSpace()->id;
        $fields = $this->simulation->fields($user, $spaceId);

        if ($fields === null) {
            return back();
        }

        if (isset($fields['item_id'])) {
            $this->applyChange($request, $fields);
        } else {
            $request->merge($fields);
            $this->writer->create($user, $spaceId, app(StoreForecastItemRequest::class)->line());
        }

        $this->simulation->forget($user, $spaceId);

        return back();
    }

    /**
     * Keeps the line as the user changed it in the add sheet opened from the
     * simulation, in place of the one simulated.
     */
    public function keep(StoreForecastItemRequest $request): RedirectResponse
    {
        $user = $request->user();
        $spaceId = $user->activeSpace()->id;

        $this->writer->create($user, $spaceId, $request->line());
        $this->simulation->forget($user, $spaceId);

        return back();
    }

    /**
     * Saves the change as the user changed it in the line sheet opened from
     * the simulation, in place of the one simulated.
     */
    public function keepChange(UpdateForecastItemRequest $request, ForecastItem $item): RedirectResponse
    {
        $user = $request->user();

        $this->writer->change($user, $item, $request->edit());
        $this->simulation->forget($user, $user->activeSpace()->id);

        return back();
    }

    public function destroy(Request $request): RedirectResponse
    {
        $user = $request->user();

        $this->simulation->forget($user, $user->activeSpace()->id);

        return back();
    }

    /**
     * Saves the simulated change, checked as the line sheet's save checks it.
     * A line the user no longer forecasts has nothing to change.
     *
     * @param  array<string, mixed>  $fields
     */
    private function applyChange(Request $request, array $fields): void
    {
        $user = $request->user();
        $item = $this->simulation->changedItem($user, $user->activeSpace()->id);

        if ($item === null) {
            return;
        }

        $request->merge(Arr::except($fields, 'item_id'));
        $request->route()->setParameter('item', $item);

        $this->writer->change($user, $item, app(UpdateForecastItemRequest::class)->edit());
    }
}
