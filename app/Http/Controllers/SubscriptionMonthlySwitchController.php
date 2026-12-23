<?php

namespace App\Http\Controllers;

use App\Actions\Subscription\ReleaseMonthlySwitch;
use App\Models\Subscription;
use App\Models\User;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Stripe\Exception\ApiErrorException;

/**
 * "Keep yearly" on the billing page: takes back a switch to monthly the user
 * took in the cancel flow, while the renewal it happens on is still to come.
 */
class SubscriptionMonthlySwitchController extends Controller
{
    public function destroy(Request $request, ReleaseMonthlySwitch $releaseMonthlySwitch): RedirectResponse
    {
        /** @var User $user */
        $user = $request->user();
        $subscription = $user->subscription('default');

        if (! $subscription instanceof Subscription || ! $subscription->hasScheduledMonthlySwitch() || $user->cannotUseStripe()) {
            return $this->backWithError(__('There is no switch to monthly to undo on this plan.'));
        }

        $renewal = $subscription->switches_to_monthly_at;

        try {
            $releaseMonthlySwitch->handle($subscription);
        } catch (ApiErrorException $exception) {
            report($exception);

            return $this->backWithError(__('We could not update your plan. Please try again in a few minutes.'));
        }

        return back()->with('success', __('Your plan stays yearly. It renews on :date as usual.', [
            'date' => $user->localDate($renewal),
        ]));
    }

    private function backWithError(string $message): RedirectResponse
    {
        return back()->withErrors(['monthlySwitch' => $message]);
    }
}
