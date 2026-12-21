<?php

namespace App\Http\Controllers\Forecast;

use App\Enums\RecurringChargeKindSource;
use App\Http\Controllers\Controller;
use App\Http\Requests\Forecast\UpdateRecurringChargeKindRequest;
use App\Models\ForecastRecurringKind;
use Illuminate\Http\RedirectResponse;

/**
 * Moving a recurring charge to Subscriptions or Fixed, or dismissing it as
 * not recurring: by hand for everyone, and over the AI's classification for
 * Pro users. A null kind puts it back to unclassified (restoring a dismissed
 * charge) without sending it to the AI again. Undoing a dismissal sends the
 * kind back, which then counts as the user's even if the AI had given it.
 * The choice stands until the user moves it again; the AI never overrides it.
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
            ['kind' => $request->kind(), 'source' => RecurringChargeKindSource::User],
        );

        return back();
    }
}
