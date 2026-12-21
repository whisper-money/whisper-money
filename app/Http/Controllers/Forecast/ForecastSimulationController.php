<?php

namespace App\Http\Controllers\Forecast;

use App\Http\Controllers\Controller;
use App\Http\Requests\Forecast\StoreForecastItemRequest;
use App\Services\Forecast\ForecastItemWriter;
use App\Services\Forecast\ForecastSimulation;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;

/**
 * "See it first in the forecast" on the forecast page's add sheet: the user
 * describes a line the way they would add it, and the page shows the
 * forecast with it before they decide.
 * Simulating stores nothing (see ForecastSimulation); keeping it adds the
 * line to their plan, and discarding it leaves the forecast as it was. Each
 * answers with the page the user came from.
 */
class ForecastSimulationController extends Controller
{
    public function __construct(private readonly ForecastSimulation $simulation) {}

    public function store(StoreForecastItemRequest $request): RedirectResponse
    {
        $user = $request->user();

        $this->simulation->put($user, $user->activeSpace()->id, $request->lineFields());

        return back();
    }

    /**
     * Keeps the simulated line as a line of the plan. Its fields are checked
     * again as if the user added it now: the session may outlive an account,
     * a category or the date it was simulated with.
     */
    public function apply(Request $request, ForecastItemWriter $writer): RedirectResponse
    {
        $user = $request->user();
        $spaceId = $user->activeSpace()->id;
        $fields = $this->simulation->fields($user, $spaceId);

        if ($fields !== null) {
            $request->merge($fields);
            $writer->create($user, $spaceId, app(StoreForecastItemRequest::class)->line());
            $this->simulation->forget($user, $spaceId);
        }

        return back();
    }

    /**
     * Keeps the line as the user changed it in the add sheet opened from the
     * simulation, in place of the one simulated.
     */
    public function keep(StoreForecastItemRequest $request, ForecastItemWriter $writer): RedirectResponse
    {
        $user = $request->user();
        $spaceId = $user->activeSpace()->id;

        $writer->create($user, $spaceId, $request->line());
        $this->simulation->forget($user, $spaceId);

        return back();
    }

    public function destroy(Request $request): RedirectResponse
    {
        $user = $request->user();

        $this->simulation->forget($user, $user->activeSpace()->id);

        return back();
    }
}
