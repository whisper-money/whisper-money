<?php

namespace App\Http\Controllers\Forecast;

use App\Http\Controllers\Controller;
use App\Http\Requests\Forecast\ShowRecurringChargeRequest;
use App\Services\Forecast\RecurringChargeHistory;
use Illuminate\Http\JsonResponse;

/**
 * One recurring charge opened from the Transactions page's panel: what it
 * cost each of the last 12 months and the transactions it was detected from.
 * Loaded when the user opens it, so the panel's own payload stays small.
 */
class ForecastRecurringChargeController extends Controller
{
    public function show(ShowRecurringChargeRequest $request, RecurringChargeHistory $history): JsonResponse
    {
        return response()->json($history->of($request->user(), $request->charge()));
    }
}
