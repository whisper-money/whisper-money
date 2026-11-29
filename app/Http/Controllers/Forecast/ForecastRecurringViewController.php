<?php

namespace App\Http\Controllers\Forecast;

use App\Http\Controllers\Controller;
use App\Http\Requests\Forecast\MarkRecurringChargesSeenRequest;
use App\Models\ForecastRecurringView;
use Illuminate\Http\RedirectResponse;
use Illuminate\Support\Str;

/**
 * Opening the "Recurring charges" panel: the charges it showed as new are
 * seen from then on, so the header button stops counting them. A key seen
 * before keeps the day it was first seen.
 */
class ForecastRecurringViewController extends Controller
{
    public function store(MarkRecurringChargesSeenRequest $request): RedirectResponse
    {
        $userId = $request->user()->id;
        $spaceId = $request->user()->activeSpace()->id;
        $seenAt = now();

        ForecastRecurringView::query()->insertOrIgnore(array_map(fn (string $key): array => [
            'id' => (string) Str::uuid7(),
            'user_id' => $userId,
            'space_id' => $spaceId,
            'charge_key' => $key,
            'seen_at' => $seenAt,
        ], $request->keys()));

        return back();
    }
}
