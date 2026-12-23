<?php

namespace App\Http\Controllers\OpenBanking;

use App\Actions\OpenBanking\RepointSiblingConnections;
use App\Contracts\BankingProviderInterface;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingProvider;
use App\Enums\BankingSyncTrigger;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Http\Controllers\Controller;
use App\Http\Controllers\OpenBanking\Concerns\CreatesAccountsFromPending;
use App\Http\Controllers\OpenBanking\Concerns\HandlesSubscriptionGate;
use App\Http\Requests\OpenBanking\StartAuthorizationRequest;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\BankingConnection;
use App\Models\User;
use App\Services\AccountUserCurrencyService;
use App\Support\BankLogo;
use Illuminate\Database\Eloquent\SoftDeletingScope;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Auth;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Str;
use Inertia\Inertia;
use Inertia\Response;

class AuthorizationController extends Controller
{
    use CreatesAccountsFromPending;
    use HandlesSubscriptionGate;

    public function __construct(private RepointSiblingConnections $repointSiblingConnections) {}

    /**
     * Start the bank authorization flow.
     */
    public function store(StartAuthorizationRequest $request, BankingProviderInterface $provider): JsonResponse|RedirectResponse
    {
        $user = auth()->user();

        if ($this->shouldBlockOpenBankingAccess($user, BankingProvider::EnableBanking)) {
            return $this->subscribeJsonResponse($user);
        }

        $validated = $request->validated();

        $redirectUrl = config('services.enablebanking.redirect_url');
        $stateToken = Str::random(40);

        try {
            $result = $provider->startAuthorization(
                $validated['aspsp_name'],
                $validated['country'],
                $redirectUrl,
                $stateToken,
            );
        } catch (TransientBankingProviderException $e) {
            return response()->json(['message' => $e->userMessage()], 503);
        }

        $connection = $user->bankingConnections()->create([
            'provider' => BankingProvider::EnableBanking,
            'authorization_id' => $result['authorization_id'],
            'state_token' => $stateToken,
            'aspsp_name' => $validated['aspsp_name'],
            'aspsp_country' => $validated['country'],
            'aspsp_logo' => BankLogo::acceptedOrNull($validated['logo'] ?? null),
            'status' => BankingConnectionStatus::Pending,
        ]);

        return response()->json([
            'redirect_url' => $result['url'],
            'connection_id' => $connection->id,
        ]);
    }

    /**
     * Re-authorize an existing EnableBanking connection whose session has been revoked.
     */
    public function reauthorize(Request $request, BankingConnection $connection, BankingProviderInterface $provider): JsonResponse
    {
        if ($connection->user_id !== auth()->id()) {
            abort(403);
        }

        if ($this->shouldBlockOpenBankingAccess($request->user(), BankingProvider::EnableBanking)) {
            return $this->subscribeJsonResponse($request->user());
        }

        try {
            $result = $this->startReauthorization($connection, $provider);
        } catch (TransientBankingProviderException $e) {
            return response()->json(['error' => $e->userMessage()], 503);
        }

        if (isset($result['error'])) {
            return response()->json(['error' => $result['error']], 422);
        }

        return response()->json([
            'redirect_url' => $result['url'],
            'connection_id' => $connection->id,
        ]);
    }

    /**
     * Start reconnect flow from email or UI links.
     */
    public function reconnect(Request $request, BankingConnection $connection, BankingProviderInterface $provider): RedirectResponse
    {
        if ($connection->user_id !== auth()->id()) {
            abort(403);
        }

        if ($this->shouldBlockOpenBankingAccess($request->user(), BankingProvider::EnableBanking)) {
            return $this->subscribeRedirectResponse($request->user());
        }

        try {
            $result = $this->startReauthorization($connection, $provider);
        } catch (TransientBankingProviderException $e) {
            $result = ['error' => $e->userMessage()];
        }

        if (isset($result['error'])) {
            return redirect()->route('settings.connections.index')
                ->with('error', $result['error']);
        }

        return redirect()->away($result['url']);
    }

    /**
     * @return array{url?: string, authorization_id?: string, error?: string}
     */
    private function startReauthorization(BankingConnection $connection, BankingProviderInterface $provider): array
    {
        if (! $connection->isEnableBanking()) {
            return ['error' => 'Only EnableBanking connections can be re-authorized.'];
        }

        // Active is in here so the user can renew a healthy consent before it
        // lapses: the alternative is a few days of broken syncing at the end of
        // every window. Which day the offer appears is the UI's and the warning
        // email's business, not this gate's.
        $renewable = $connection->isActive()
            || $connection->isExpired()
            || $connection->status === BankingConnectionStatus::Error
            || $this->isAbandonedReauthorization($connection);

        if (! $renewable) {
            return ['error' => 'Only active, error, expired or unfinished reconnects can be re-authorized.'];
        }

        $redirectUrl = config('services.enablebanking.redirect_url');
        $stateToken = Str::random(40);

        $result = $provider->startAuthorization(
            $connection->aspsp_name,
            $connection->aspsp_country,
            $redirectUrl,
            $stateToken,
        );

        $connection->update([
            'authorization_id' => $result['authorization_id'],
            'state_token' => $stateToken,
            // A healthy connection stays Active through an early renewal. Its
            // current consent still works, so syncing carries on while the user
            // is at the bank, and abandoning the flow there leaves a working
            // connection working. Only an unusable one has nothing to lose by
            // going Pending. This write's `updated_at` is when the reconnect
            // started: past BankingConnection::ABANDONED_RECONNECT_GRACE_MINUTES
            // the Pending connection counts as broken again, so leave a Pending
            // row unwritten until the callback lands.
            'status' => $connection->isActive()
                ? BankingConnectionStatus::Active
                : BankingConnectionStatus::Pending,
            'error_message' => null,
        ]);

        return $result;
    }

    /**
     * A Pending connection that already has accounts is a re-authorization the
     * user left at the bank. No callback ever comes for an abandoned flow, and
     * the scheduled sync skips Pending, so without this it is stuck for good.
     * A first connection is Pending with no accounts, and stays out of here.
     */
    private function isAbandonedReauthorization(BankingConnection $connection): bool
    {
        return $connection->status === BankingConnectionStatus::Pending
            && $connection->accounts()->exists();
    }

    /**
     * Handle the callback from bank authorization.
     *
     * This route is intentionally unauthenticated. iOS PWAs hand the bank redirect
     * back to the system browser (Safari), where the app session does not exist, so
     * the connection is resolved from the signed state token EnableBanking echoes
     * back rather than from the logged-in session.
     *
     * That split is also a race: the return URL is back inside the PWA scope, so
     * iOS may deliver it to the app, to Safari, or to both. The context that did
     * not run the SCA reports `access_denied` seconds after the flow starts and
     * soft-deletes the connection the other one is still authorizing. So the
     * callback carrying a code the provider accepts wins whatever the arrival
     * order: a code EnableBanking honours is proof the user did authorize, and
     * nothing weaker resurrects a row. Completion burns the state token, which
     * is what keeps a finished connection out of a second callback's reach.
     */
    public function callback(Request $request, BankingProviderInterface $provider, AccountUserCurrencyService $accountUserCurrencyService): RedirectResponse|Response
    {
        $connection = $this->resolveConnectionFromState($request);

        $user = $this->resolveCallbackUser($request, $connection);

        if (! $user instanceof User) {
            return $user;
        }

        if ($request->has('error')) {
            return $this->handleAuthorizationError($request, $user, $connection);
        }

        $code = $request->query('code');

        // query() hands back an array for ?code[]=, which is truthy but not a code.
        if (! $code || ! is_string($code)) {
            return $this->finishWithError($user, 'No authorization code received.', $connection);
        }

        $sessionData = $this->createProviderSession($provider, $code, $connection);

        if ($sessionData === null) {
            return $this->finishWithError($user, 'Failed to connect to your bank. Please try again.', $connection);
        }

        $connection ??= $this->findPendingConnectionForSession($user, $sessionData);

        if (! $connection) {
            return $this->finishWithError($user, 'No pending connection found.');
        }

        // Undo the cancellation an orphaned context sent while the user was
        // still at their bank. See the race in this method's docblock.
        if ($connection->trashed()) {
            $connection->restore();
        }

        $isReconnect = $connection->accounts()->exists();

        if ($isReconnect) {
            return $this->completeReconnect($connection, $sessionData);
        }

        return $this->completeFirstConnection($user, $connection, $sessionData, $accountUserCurrencyService);
    }

    /**
     * Exchange the authorization code for a provider session, or null when the
     * exchange fails. A failed exchange burns the state token with it.
     *
     * @return array<string, mixed>|null
     */
    private function createProviderSession(BankingProviderInterface $provider, string $code, ?BankingConnection $connection): ?array
    {
        try {
            return $provider->createSession($code);
        } catch (\Throwable $e) {
            Log::error('EnableBanking session creation failed', ['error' => $e->getMessage()]);

            if ($connection) {
                $connection->update(['state_token' => null]);
            }

            return null;
        }
    }

    /**
     * Point a connection that already has accounts at its new session and resync it.
     *
     * @param  array<string, mixed>  $sessionData
     */
    private function completeReconnect(BankingConnection $connection, array $sessionData): RedirectResponse|Response
    {
        $connection->activateWithSession($sessionData, ['state_token' => null]);

        $siblingUids = $this->repointSiblingConnections->handle($connection, $sessionData);
        $this->refreshAccountIds($connection, $sessionData['accounts'], $siblingUids);

        SyncBankingConnectionJob::dispatch($connection, trigger: BankingSyncTrigger::Reconnect);

        return $this->finishRedirect('settings.connections.index', [], 'success', __('Bank account reconnected successfully.'), $connection);
    }

    /**
     * Park the fetched accounts on the connection so the user can map them.
     *
     * Onboarding skips the mapping screen: every account is created up front so the
     * user lands back on the onboarding step with data already syncing.
     *
     * @param  array<string, mixed>  $sessionData
     */
    private function completeFirstConnection(User $user, BankingConnection $connection, array $sessionData, AccountUserCurrencyService $accountUserCurrencyService): RedirectResponse|Response
    {
        $connection->update([
            'session_id' => $sessionData['session_id'],
            'status' => BankingConnectionStatus::AwaitingMapping,
            'valid_until' => $sessionData['access']['valid_until'] ?? null,
            'pending_accounts_data' => $sessionData['accounts'],
            'state_token' => null,
        ]);

        // The new session has just revoked the one any sibling still holds,
        // whether or not the user finishes mapping this connection.
        $this->repointSiblingConnections->handle($connection, $sessionData);

        if (! $user->isOnboarded()) {
            // One account is not a choice, so onboarding does not stop to ask
            // about it. More than one is: a joint account or a card nobody uses
            // is exactly what muddies a first picture, and the accounts hub has
            // a screen for picking. The connection stays AwaitingMapping until
            // they answer, which is what `OnboardingController::pendingMapping`
            // reads it from.
            if (count($connection->mappablePendingAccounts()) > 1) {
                return $this->finishRedirect('onboarding', ['step' => 'create-account'], connection: $connection);
            }

            $this->createAccountsFromPending($user, $connection, $accountUserCurrencyService);
            SyncBankingConnectionJob::dispatch($connection, trigger: BankingSyncTrigger::Connect);

            return $this->finishRedirect('onboarding', ['step' => 'create-account'], 'success', 'Bank account connected successfully.', $connection);
        }

        return $this->finishRedirect('open-banking.map-accounts', ['connection' => $connection], connection: $connection);
    }

    /**
     * Clean up after an authorization the bank did not complete.
     *
     * A pending connection that already has accounts is a reconnect, so it is kept
     * and marked as failing. A brand new one has nothing worth keeping.
     *
     * Only the connection the state token names is touched. The old fallback -
     * the user's latest pending connection - deleted whatever it happened to
     * find: in production an error belonging to a 10:57 attempt deleted the
     * connection started at 09:41. An error we cannot attribute is still shown
     * to the user, but it takes no row down with it.
     *
     * The state token deliberately survives an error, so the winner of the race
     * in callback() can still claim this attempt.
     */
    private function handleAuthorizationError(Request $request, User $user, ?BankingConnection $connection): RedirectResponse|Response
    {
        $errorCode = $request->query('error');
        $errorDescription = $request->query('error_description');
        $errorMessage = $this->authorizationErrorMessage(
            is_string($errorCode) ? $errorCode : null,
            is_string($errorDescription) ? $errorDescription : null,
        );

        // The bank is logged because these failures are bank-specific, and the
        // connection row is about to be deleted on one of the branches below.
        Log::warning('EnableBanking authorization error', [
            'error' => $errorCode,
            'description' => $errorDescription,
            'aspsp_name' => $connection?->aspsp_name,
            'connection_id' => $connection?->id,
        ]);

        // An Active connection can only be here because the user started an
        // early renewal and did not finish it. Backing out of the bank's screen
        // is a perfectly reasonable thing to do, and the consent the connection
        // already holds is untouched, so it keeps syncing as if nothing had
        // happened. Only a connection that was already unusable is recorded as
        // failed - or dropped, when there is nothing behind it yet.
        if ($connection && ! $connection->isActive()) {
            if ($connection->accounts()->exists()) {
                $connection->update([
                    'status' => BankingConnectionStatus::Error,
                    'error_message' => $errorMessage,
                ]);
            } else {
                $connection->delete();
            }
        }

        return $this->finishWithError($user, $errorMessage, $connection);
    }

    /**
     * The message the user sees when an authorization comes back as an error.
     *
     * `access_denied` is the only code the user causes, and the only one whose
     * description is worth showing ("Cancelled by user"). The rest are ours or the
     * bank's to fix and arrive either with no description at all or with
     * untranslated prose addressed to us, so they get our own copy — worded
     * without pinning it on the bank, since `invalid_client` is our credentials.
     */
    private function authorizationErrorMessage(?string $errorCode, ?string $errorDescription): string
    {
        if ($errorCode !== 'access_denied') {
            return __('We could not complete the connection with your bank. Please try again later.');
        }

        return $errorDescription === null || $errorDescription === ''
            ? __('Authorization was denied or cancelled.')
            : $errorDescription;
    }

    /**
     * Abandon the callback with a message, sending the user wherever they came from.
     *
     * A user still onboarding has no connections screen to land on yet.
     */
    private function finishWithError(User $user, string $message, ?BankingConnection $connection = null): RedirectResponse|Response
    {
        if ($user->isOnboarded()) {
            return $this->finishRedirect('settings.connections.index', [], 'error', $message);
        }

        // The onboarding hub has a screen for this, and it can only name the
        // bank if we name it here: an unfinished connection has just been
        // deleted, so there is no row left to read it off. The country goes with
        // it because the provider keys a bank by the (name, country) pair, which
        // is what makes the retry one tap rather than a fresh search.
        $params = ['step' => 'create-account'];

        if ($connection?->aspsp_name && $connection->aspsp_country) {
            $params['connect_error'] = $connection->aspsp_name;
            $params['connect_country'] = $connection->aspsp_country;
        }

        return $this->finishRedirect('onboarding', $params, 'error', $message, $connection);
    }

    /**
     * The user a callback is finalized for, or the response that stops it.
     *
     * A session signed in as someone other than the connection's owner is
     * refused before the code is exchanged, and the connection is left as it
     * was. A callback without a session (the PWA handing the redirect to
     * Safari) is not refused for that: the state token is all it has.
     *
     * Both warnings log presence only: the state token and the code are credentials.
     */
    private function resolveCallbackUser(Request $request, ?BankingConnection $connection): User|RedirectResponse|Response
    {
        $context = [
            'has_state' => $request->has('state'),
            'has_code' => $request->has('code'),
        ];

        if ($connection && Auth::check() && Auth::id() !== $connection->user_id) {
            Log::warning('EnableBanking callback does not belong to the signed-in user', ['connection_id' => $connection->id, ...$context]);

            return $this->finishWithError(auth()->user(), __('This bank connection was started from a different account. Sign in with that account and connect the bank again.'));
        }

        $user = $connection ? $connection->user : auth()->user();

        if (! $user instanceof User) {
            // Silent until now, which made "the bank never came back" and "it
            // came back and we dropped it" indistinguishable in the logs.
            Log::warning('EnableBanking callback could not be attributed to a user', $context);

            return redirect()->route('login')
                ->with('error', __('Please log back in to finish connecting your bank account.'));
        }

        return $user;
    }

    /**
     * Resolve the connection a callback belongs to from the state token EnableBanking
     * echoes back. This works without a logged-in session.
     */
    private function resolveConnectionFromState(Request $request): ?BankingConnection
    {
        $stateToken = $request->query('state');

        if (! is_string($stateToken) || $stateToken === '') {
            return null;
        }

        // Trashed rows count: a cancelled attempt is exactly what the winner of
        // the race in callback() has to land on. `state_token` is unique, so a
        // trashed row still holds the index and this stays single-valued.
        return BankingConnection::query()
            ->withoutGlobalScope(SoftDeletingScope::class)
            ->where('state_token', $stateToken)
            ->first();
    }

    /**
     * Finish a callback, accounting for the unauthenticated PWA case.
     *
     * When the callback runs without a session (Safari), the destination routes are
     * behind auth middleware and the user is not logged in on this browser. The
     * connection has already been finalized server-side, so render a standalone page
     * telling the user to return to the app rather than bouncing them to login.
     *
     * @param  array<string, mixed>  $params
     */
    private function finishRedirect(string $route, array $params, ?string $flashKey = null, ?string $flashMessage = null, ?BankingConnection $connection = null): RedirectResponse|Response
    {
        if (! Auth::check()) {
            return Inertia::render('open-banking/connection-complete', [
                'status' => $flashKey === 'error' ? 'error' : 'success',
                'message' => $flashMessage ?? __('Your bank account is connected.'),
                // Naming the bank is what tells the user this page is about the
                // thing they just did, rather than a stray tab they should worry
                // about. It is the only thing they can recognise here: this
                // browser has no session, so the page knows nothing else.
                'bank' => $connection?->aspsp_name,
            ]);
        }

        $redirect = redirect()->route($route, $params);

        if ($flashKey !== null && $flashMessage !== null) {
            $redirect->with($flashKey, $flashMessage);
        }

        return $redirect;
    }

    /**
     * Find the pending connection that belongs to the callback session.
     *
     * Multiple reconnection flows may be pending at the same time. Never pick an
     * arbitrary latest connection, because that can attach one bank's session and
     * transactions to another bank's existing account.
     *
     * @param  array{aspsp?: array{name?: string, country?: string}, accounts?: array<int, array<string, mixed>>}  $sessionData
     */
    private function findPendingConnectionForSession(User $user, array $sessionData): ?BankingConnection
    {
        $pendingConnections = $user->bankingConnections()
            ->where('status', BankingConnectionStatus::Pending)
            ->get();

        if ($pendingConnections->isEmpty()) {
            return null;
        }

        $aspspName = $sessionData['aspsp']['name'] ?? null;
        $aspspCountry = $sessionData['aspsp']['country'] ?? null;

        if (is_string($aspspName) && is_string($aspspCountry)) {
            $matchedByInstitution = $pendingConnections
                ->first(fn (BankingConnection $connection): bool => $connection->aspsp_name === $aspspName
                    && $connection->aspsp_country === $aspspCountry);

            if ($matchedByInstitution) {
                return $matchedByInstitution;
            }
        }

        $ibans = collect($sessionData['accounts'] ?? [])
            ->map(fn (array $account): ?string => $account['account_id']['iban'] ?? null)
            ->filter()
            ->values();

        if ($ibans->isNotEmpty()) {
            $matchedByIban = $pendingConnections
                ->first(fn (BankingConnection $connection): bool => $connection->accounts()
                    ->whereIn('iban', $ibans)
                    ->exists());

            if ($matchedByIban) {
                return $matchedByIban;
            }
        }

        if ($pendingConnections->count() === 1) {
            return $pendingConnections->first();
        }

        Log::warning('Unable to disambiguate pending EnableBanking callback', [
            'user_id' => $user->id,
            'pending_connection_ids' => $pendingConnections->pluck('id')->all(),
            'aspsp_name' => is_string($aspspName) ? $aspspName : null,
            'aspsp_country' => is_string($aspspCountry) ? $aspspCountry : null,
        ]);

        return null;
    }

    /**
     * Refresh external_account_id and iban on existing accounts after a reconnect.
     *
     * Enable Banking issues new account UIDs with every new session, so the stored
     * external_account_id values become invalid as soon as the old session expires.
     *
     * Matching strategy (in priority order):
     *   1. Match by IBAN — reliable when the account was created after the iban column existed.
     *   2. Positional fallback — match by creation order for legacy accounts without a stored IBAN.
     *      Uids a sibling connection has already claimed by IBAN are never handed out here.
     *
     * An account neither step matches is one the new session does not cover (a
     * closed account, say), so it is unlinked rather than left holding a uid of
     * the session this reconnect just replaced: the sync skips an unlinked
     * account, whereas the old uid answers CLOSED_SESSION and would expire the
     * whole connection along with the session it was just given.
     *
     * @param  array<int, array<string, mixed>>  $newAccounts
     * @param  list<string>  $siblingUids
     */
    private function refreshAccountIds(BankingConnection $connection, array $newAccounts, array $siblingUids = []): void
    {
        if (empty($newAccounts)) {
            return;
        }

        $existingAccounts = $connection->accounts()->orderBy('created_at')->get();

        $unmatchedNew = collect($newAccounts);
        $unmatchedExisting = collect();

        foreach ($existingAccounts as $account) {
            if ($account->iban) {
                $matched = $unmatchedNew->first(fn (array $data) => ($data['account_id']['iban'] ?? null) === $account->iban);

                if ($matched) {
                    $account->update([
                        'external_account_id' => $matched['uid'],
                        'iban' => $matched['account_id']['iban'] ?? $account->iban,
                    ]);
                    $unmatchedNew = $unmatchedNew->reject(fn (array $data) => ($data['uid'] ?? null) === $matched['uid'])->values();

                    continue;
                }
            }

            $unmatchedExisting->push($account);
        }

        $unmatchedNew = $unmatchedNew->reject(fn (array $data) => in_array($data['uid'] ?? null, $siblingUids, true))->values();

        foreach ($unmatchedExisting as $index => $account) {
            $newAccountData = $unmatchedNew->get($index);

            if (! $newAccountData) {
                $account->update(['external_account_id' => null]);

                continue;
            }

            $account->update([
                'external_account_id' => $newAccountData['uid'],
                'iban' => $newAccountData['account_id']['iban'] ?? null,
            ]);
        }
    }
}
