<?php

namespace App\Http\Controllers\Forecast;

use App\Http\Controllers\Controller;
use App\Http\Requests\Forecast\UpdateRecurringChargeKindRequest;
use App\Models\ForecastRecurringKind;
use Illuminate\Http\RedirectResponse;

/**
 * Moving a recurring charge between Subscriptions and Fixed when the kind
 * worked out for it (see RecurringChargesPresenter) is wrong. The choice
 * stands until the user moves it again.
 */
class ForecastRecurringKindController extends Controller
{
    public function update(UpdateRecurringChargeKindRequest $request): RedirectResponse
    {
        ForecastRecurringKind::query()->updateOrCreate(
            [
                'user_id' => $request->user()->id,
                'space_id' => $request->user()->activeSpace()->id,
                'charge_key' => $request->charge()->key,
            ],
            ['kind' => $request->kind()],
        );

        return back();
    }
}
