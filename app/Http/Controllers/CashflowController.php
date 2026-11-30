<?php

namespace App\Http\Controllers;

use App\Services\Forecast\ForecastAudience;
use App\Services\Forecast\ForecastRestOfMonth;
use App\Support\CustomDateRange;
use App\Support\PeriodSelection;
use Illuminate\Http\Request;
use Illuminate\Support\Str;
use Inertia\Inertia;
use Inertia\Response;

class CashflowController extends Controller
{
    public function __invoke(Request $request, ForecastAudience $forecastAudience): Response
    {
        // categories, accounts and banks arrive via HandleInertiaRequests::share().
        return Inertia::render('cashflow/index', [
            ...$this->periodProps($request),
            'compare' => $request->boolean('compare'),
            // Isolating lives in the comparison, as the page's URL writes it.
            'category' => $request->boolean('compare') ? $this->isolatedCategory($request) : null,
            ...$this->forecastProps($request, $forecastAudience),
        ]);
    }

    /**
     * The period on screen: a free `from`/`to` range when `period_type` is
     * `custom` and the range is valid, otherwise a calendar month, quarter or
     * year (the month in progress when nothing valid was asked for).
     *
     * @return array{period: ?string, periodType: string, from: ?string, to: ?string}
     */
    private function periodProps(Request $request): array
    {
        $range = $request->query('period_type') === 'custom' ? CustomDateRange::fromRequest($request) : null;

        if ($range !== null) {
            return ['period' => null, 'periodType' => 'custom', 'from' => $range->from, 'to' => $range->to];
        }

        $selection = PeriodSelection::fromRequest($request);

        return ['period' => $selection->period, 'periodType' => $selection->type, 'from' => null, 'to' => null];
    }

    /**
     * The category isolated across the page, when the query names one. Only
     * its shape is checked here: every figure is read through the user's own
     * transactions, so someone else's id isolates nothing.
     */
    private function isolatedCategory(Request $request): ?string
    {
        $category = $request->query('category');

        return is_string($category) && Str::isUuid($category) ? $category : null;
    }

    /**
     * Behind the Forecast flag, what the forecast still expects for the rest
     * of the month in progress. Deferred, so the page paints first; the page
     * shows it only while the month in progress is on screen. Without the
     * flag, no prop at all.
     *
     * @return array<string, mixed>
     */
    private function forecastProps(Request $request, ForecastAudience $forecastAudience): array
    {
        if (! $forecastAudience->isActive($request->user())) {
            return [];
        }

        return [
            'forecastRestOfMonth' => Inertia::defer(fn (): ?array => app(ForecastRestOfMonth::class)->for($request->user())),
        ];
    }
}
