<?php

namespace App\Http\Middleware;

use App\Enums\BankingProvider;
use App\Enums\BankingSyncTrigger;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\BankingConnection;
use App\Models\User;
use App\Services\Banking\PsuHeaders;
use Closure;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Cache;
use Symfony\Component\HttpFoundation\Response;

/**
 * Syncs the user's EnableBanking connections when they open the app, sending
 * their own request headers as PSU headers so the bank serves it as an online
 * fetch: fresh transactions without spending the four background fetches a
 * day the scheduled sync lives on.
 *
 * "Opening the app" is a full page load: Inertia navigations after it are XHR
 * requests carrying `X-Inertia`, and those are left alone, as are the
 * `fetch()` calls a page makes, which do not ask for `text/html` by name.
 */
class SyncBanksOnAppOpen
{
    /**
     * At most one round of online syncs per user in this window, however many
     * tabs or reloads they open.
     */
    private const int USER_COOLDOWN_MINUTES = 30;

    /**
     * A connection synced more recently than this, by the schedule or by the
     * user, has nothing new enough to be worth asking the bank for.
     */
    private const int RECENTLY_SYNCED_MINUTES = 15;

    /**
     * @param  Closure(Request): (Response)  $next
     */
    public function handle(Request $request, Closure $next): Response
    {
        return $next($request);
    }

    /**
     * After the response has been sent, so the page never waits on it.
     */
    public function terminate(Request $request, Response $response): void
    {
        $user = $request->user();

        if (! $user instanceof User || ! $this->isAppOpen($request, $response) || $user->isRestrictedSharedAccount()) {
            return;
        }

        if (! Cache::add("banking:app-open-sync:{$user->id}", true, now()->addMinutes(self::USER_COOLDOWN_MINUTES))) {
            return;
        }

        $psuHeaders = PsuHeaders::fromRequest($request);

        $user->bankingConnections()
            ->where('provider', BankingProvider::EnableBanking)
            ->syncableState()
            ->notSyncedSince(now()->subMinutes(self::RECENTLY_SYNCED_MINUTES))
            ->with('user.subscriptions')
            ->get()
            ->reject(fn (BankingConnection $connection): bool => $connection->isOffOwnersPlan())
            ->each(fn (BankingConnection $connection) => SyncBankingConnectionJob::dispatch(
                $connection,
                trigger: BankingSyncTrigger::AppOpened,
                psuHeaders: $psuHeaders,
            ));
    }

    private function isAppOpen(Request $request, Response $response): bool
    {
        return config('services.enablebanking.enabled')
            && $request->isMethod('GET')
            && ! $request->hasHeader('X-Inertia')
            && str_contains((string) $request->header('Accept'), 'text/html')
            && $response->isSuccessful();
    }
}
