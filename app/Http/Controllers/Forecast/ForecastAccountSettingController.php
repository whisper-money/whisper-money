<?php

namespace App\Http\Controllers\Forecast;

use App\Http\Controllers\Controller;
use App\Http\Requests\Forecast\UpdateForecastAccountSettingRequest;
use App\Models\Account;
use App\Models\ForecastAccountSetting;
use App\Services\Forecast\RecurringCharges;
use Illuminate\Http\RedirectResponse;

/**
 * The wanted minimum, the yearly rate and whether the forecast covers an
 * account. An account left out of the forecast has no page of its own any
 * more, so leaving out the one being looked at lands on the forecast's
 * default account; any other change stays where the user was. Covering
 * an account or not changes which charges repeat, so it forgets the
 * recurring charges kept for the space (see RecurringCharges).
 */
class ForecastAccountSettingController extends Controller
{
    public function update(UpdateForecastAccountSettingRequest $request, Account $account, RecurringCharges $recurringCharges): RedirectResponse
    {
        $settings = $request->settings();

        ForecastAccountSetting::query()->updateOrCreate(['account_id' => $account->id], $settings);

        if (array_key_exists('included', $settings)) {
            $recurringCharges->forget($request->user(), $account->space_id);
        }

        if (($settings['included'] ?? true) === false && $this->cameFrom($account)) {
            return to_route('forecast.index');
        }

        return back();
    }

    /**
     * Whether the user changed the account from its own forecast page.
     */
    private function cameFrom(Account $account): bool
    {
        parse_str((string) parse_url(url()->previous(), PHP_URL_QUERY), $query);

        return ($query['account'] ?? null) === $account->id;
    }
}
