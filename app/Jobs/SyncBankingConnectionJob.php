<?php

namespace App\Jobs;

use App\Actions\OpenBanking\RequireUserAction;
use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingSyncLogStatus;
use App\Enums\BankingSyncTrigger;
use App\Exceptions\Banking\CarriesBankingOperation;
use App\Exceptions\Banking\EnableBankingAppAuthenticationException;
use App\Exceptions\Banking\ExpiredBankingSessionException;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Models\BankingConnection;
use App\Models\BankingSyncLog;
use App\Services\Banking\PsuContext;
use App\Services\Banking\PsuHeaderRequirements;
use App\Services\Banking\PsuHeaders;
use App\Services\Banking\Sync\BankingConnectionSyncerFactory;
use App\Services\Forecast\RecurringCharges;
use Illuminate\Bus\Queueable;
use Illuminate\Contracts\Queue\ShouldBeUnique;
use Illuminate\Contracts\Queue\ShouldQueue;
use Illuminate\Foundation\Bus\Dispatchable;
use Illuminate\Http\Client\RequestException;
use Illuminate\Http\Client\Response;
use Illuminate\Queue\InteractsWithQueue;
use Illuminate\Queue\SerializesModels;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Str;
use Sentry\State\Scope;

use function Sentry\configureScope;

class SyncBankingConnectionJob implements ShouldBeUnique, ShouldQueue
{
    use Dispatchable, InteractsWithQueue, Queueable, SerializesModels;

    /**
     * Two attempts, not three.
     *
     * The third one recovered 2 of 176 runs over a fortnight in production
     * (1.1%), and it is not free: an attempt re-syncs every account on the
     * connection - transactions and balances - against a consent the bank meters
     * at a couple of accesses a day, so it mostly spends the allowance the next
     * scheduled cycle needs. The second attempt does earn its keep, at 58
     * recoveries in 262 (22%), which is why this is 2 and not 1.
     *
     * A failure that outlives both attempts is not lost: the connection stays in
     * the scheduled rotation and is tried again on the next cycle.
     */
    public int $tries = 2;

    public int $backoff = 30;

    public int $timeout = 120;

    /**
     * Safety TTL for the unique lock in case a worker dies mid-run, matching the
     * sibling unique jobs. Without it a lock lost to a hard kill is never
     * released, and since uniqueId() is the connection id, that one connection
     * silently stops syncing for good - the same dead end this class of bug keeps
     * producing. Comfortably longer than tries x (timeout + backoff).
     */
    public int $uniqueFor = 1800;

    /**
     * Maximum number of scheduled sync cycles that will auto-retry
     * a connection in Error state before requiring manual intervention.
     * Reaching it hands the connection to the user through
     * {@see RequireUserAction}.
     */
    public const int MAX_SCHEDULED_RETRIES = 3;

    /**
     * Response headers logged verbatim on a failure, so that "the provider told
     * us to wait N" is distinguishable from "we defaulted to an hour".
     *
     * @var list<string>
     */
    private const array RATE_LIMIT_HEADERS = [
        'Retry-After',
        'RateLimit-Limit',
        'RateLimit-Remaining',
        'RateLimit-Reset',
        'X-RateLimit-Limit',
        'X-RateLimit-Remaining',
        'X-RateLimit-Reset',
    ];

    /**
     * Request query parameters worth keeping on a failed call. Allow-listed for
     * the same reason the headers above are: a query string is a place a token
     * could ride along into a log this project keeps in public.
     *
     * @var list<string>
     */
    private const array LOGGED_QUERY_PARAMS = ['date_from', 'date_to', 'strategy'];

    /**
     * Who asked for this sync. A property rather than something handle() works
     * out, because it has to travel in the serialized payload: failed() is
     * called on a fresh instance the queue unserializes, and that is the run
     * with no other trace of what triggered it.
     *
     * Deliberately not promoted, unlike its siblings. A promoted property has no
     * class-level default - the default lives on the constructor parameter - so
     * the jobs already queued when this deploys, serialized without the key,
     * would come back with it *uninitialized* rather than Scheduled, and the
     * first read would throw. A declared default is what unserialize() leaves in
     * place for a key the payload does not carry, which is also why it costs
     * those in-flight jobs nothing: SerializesModels omits a property still
     * equal to its default, so a scheduled sync does not carry the key either.
     */
    public BankingSyncTrigger $trigger = BankingSyncTrigger::Scheduled;

    /**
     * The user's own headers, when they started this sync by opening the app:
     * sent with every account request so the bank counts it as an online fetch.
     * Null for every other sync, which must stay a background one. Declared
     * with a default for the same reason as $trigger.
     */
    public ?PsuHeaders $psuHeaders = null;

    /**
     * @param  BankingSyncTrigger  $trigger  Third: callers pass $fullSync
     *                                       positionally.
     */
    public function __construct(
        public BankingConnection $bankingConnection,
        public bool $fullSync = false,
        BankingSyncTrigger $trigger = BankingSyncTrigger::Scheduled,
        ?PsuHeaders $psuHeaders = null,
    ) {
        $this->trigger = $trigger;
        $this->psuHeaders = $psuHeaders;
    }

    public function uniqueId(): string
    {
        return $this->bankingConnection->id;
    }

    public function handle(BankingConnectionSyncerFactory $syncerFactory): void
    {
        $connection = $this->bankingConnection;
        $startTime = microtime(true);
        $syncedAt = now();

        $connection->loadMissing('user');
        $this->setSentryContext($connection);

        $ownerSkipReason = $this->ownerSkipReason($connection);

        if ($ownerSkipReason !== null) {
            Log::info('Banking connection skipped for its owner, skipping sync', ['connection_id' => $connection->id, 'reason' => $ownerSkipReason]);

            $this->logSyncAttempt($connection, BankingSyncLogStatus::Skipped, $startTime, metadata: ['reason' => $ownerSkipReason]);

            return;
        }

        $syncer = $syncerFactory->make($connection);

        if ($syncer->expires() && $connection->isExpired()) {
            $this->markExpired($connection, $startTime);

            return;
        }

        if (! $this->isSyncableStatus($connection)) {
            $this->logSyncAttempt($connection, BankingSyncLogStatus::Skipped, $startTime, metadata: ['reason' => 'not_syncable', 'status' => $connection->status->value]);

            return;
        }

        $deferral = $this->deferralReason($connection);

        if ($deferral !== null) {
            $this->logSyncAttempt($connection, BankingSyncLogStatus::Skipped, $startTime, metadata: $deferral);

            return;
        }

        $psuContext = app(PsuContext::class);
        $psuContext->use($this->psuHeaders);

        try {
            $isFirstSync = ! $connection->last_synced_at || $this->fullSync;

            $metadata = $syncer->sync($connection, $isFirstSync);

            $this->recordSuccess($connection, $metadata, $syncedAt);

            $this->logSyncAttempt($connection, BankingSyncLogStatus::Success, $startTime, metadata: $metadata ?: null);
            $this->forgetRecurringCharges($connection, $isFirstSync);
        } catch (ExpiredBankingSessionException) {
            $this->markExpired($connection, $startTime);

            return;
        } catch (\Throwable $e) {
            $this->handleSyncFailure($connection, $e, $startTime);
        } finally {
            $psuContext->use(null);
        }
    }

    /**
     * Why this run should not reach the bank right now, as the metadata of the
     * skipped sync-log row, or null to go ahead.
     *
     * An online sync is not held back by a rate-limit park: the park answers a
     * spent background allowance, and an online fetch is not drawn from it.
     * It is held back instead when it could not honestly be sent as online,
     * because then it would be a background fetch the user's visit spent.
     *
     * @return array<string, mixed>|null
     */
    private function deferralReason(BankingConnection $connection): ?array
    {
        if ($this->psuHeaders !== null) {
            return $this->onlineSyncSkipReason($connection);
        }

        if (! $connection->isRateLimited()) {
            return null;
        }

        Log::info('Banking connection rate limited, skipping sync', [
            'connection_id' => $connection->id,
            'rate_limited_until' => $connection->rate_limited_until?->toIso8601String(),
        ]);

        return [
            'reason' => 'rate_limited',
            'rate_limited_until' => $connection->rate_limited_until?->toIso8601String(),
        ];
    }

    /**
     * @return array<string, mixed>|null
     */
    private function onlineSyncSkipReason(BankingConnection $connection): ?array
    {
        if (! $this->psuHeaders->isFresh()) {
            return ['reason' => 'psu_headers_stale'];
        }

        $required = app(PsuHeaderRequirements::class)->for($connection);

        if ($required === null || ! $this->psuHeaders->covers($required)) {
            return ['reason' => 'psu_headers_unavailable', 'required_psu_headers' => $required];
        }

        return null;
    }

    /**
     * An online run leaves the rate-limit park as it found it, even when its
     * own balance call was rate limited: the park guards the background
     * allowance, and an online fetch says nothing about that one.
     *
     * One that got nothing out of the bank is not recorded as a sync at all.
     * It would hold back the next scheduled runs, and those are the ones whose
     * silent streak expires a consent the bank has stopped honouring.
     *
     * @param  array<string, mixed>  $metadata
     */
    private function recordSuccess(BankingConnection $connection, array $metadata, Carbon $syncedAt): void
    {
        $isOnline = $this->psuHeaders !== null;

        if ($isOnline && ($metadata['served_nothing'] ?? false)) {
            return;
        }

        $connection->update([
            'status' => BankingConnectionStatus::Active,
            'last_synced_at' => $syncedAt,
            'error_message' => null,
            'rate_limited_until' => $isOnline ? $connection->rate_limited_until : $this->balanceRateLimitBackoff($connection, $metadata),
            'consecutive_sync_failures' => 0,
            // Syncing again is what ends a break: the next one emails anew.
            'action_required_reason' => null,
        ]);
    }

    /**
     * A first or full sync, and one right after the user connected,
     * reconnected, linked or mapped accounts, brings history in bulk, so the
     * recurring charges kept for the connection's spaces (see
     * RecurringCharges) are worked out again on the next visit. A scheduled
     * or manual sync leaves them be: they are kept for three days on purpose.
     */
    private function forgetRecurringCharges(BankingConnection $connection, bool $isFirstSync): void
    {
        $bringsHistory = in_array($this->trigger, [BankingSyncTrigger::Connect, BankingSyncTrigger::Reconnect, BankingSyncTrigger::AccountLinked, BankingSyncTrigger::AccountMapping], true);

        if (! $isFirstSync && ! $bringsHistory) {
            return;
        }

        $spaceIds = $connection->accounts()->pluck('space_id')->push($connection->space_id)->filter()->unique();

        foreach ($spaceIds as $spaceId) {
            app(RecurringCharges::class)->forget($connection->user, $spaceId);
        }
    }

    /**
     * Classify a failed run, record it, and leave the connection in the state
     * that classification calls for.
     *
     * An online run that fails is only recorded, unless the bank refused our
     * access: the backoff and the retry budget are sized for scheduled cycles
     * six hours apart, and a user reloading the app would run through them in
     * an hour. It is not retried either; the next scheduled run covers it.
     */
    private function handleSyncFailure(BankingConnection $connection, \Throwable $e, float $startTime): void
    {
        $context = $this->failureContext($connection, $e);

        if ($this->psuHeaders !== null && ! $this->isAuthError($e)) {
            Log::warning('Banking sync failed', $context);
            $this->logSyncAttempt($connection, BankingSyncLogStatus::Failed, $startTime, $e, $context);

            return;
        }

        // Only report once the connection actually gives up. Transient errors on a
        // non-final attempt are recovered by the retry and would otherwise spam one
        // warning per scheduled cycle for connections that ultimately sync fine.
        if ($this->attempts() >= $this->tries || $this->isAuthError($e)) {
            Log::log($e instanceof TransientBankingProviderException ? 'warning' : 'error', 'Banking sync failed', $context);
        }

        if ($this->isRateLimitError($e)) {
            $this->applyRateLimitBackoff($connection, $e, $context);
            $this->logSyncAttempt($connection, BankingSyncLogStatus::Failed, $startTime, $e, $context);

            return;
        }

        $this->logSyncAttempt($connection, BankingSyncLogStatus::Failed, $startTime, $e, $context);

        if ($this->isAuthError($e)) {
            $this->handlePermanentError($connection, $e);

            return;
        }

        $this->handleTemporaryError($connection, $e);
    }

    /**
     * Last resort for a job that died outside handle()'s own error handling.
     *
     * Everything raised inside handle() is already classified and recorded, and
     * leaves the connection in Error - which the status guard below returns on,
     * after the death itself has been recorded. So what reaches here is the job
     * being killed from the outside: the queue worker's timeout, an exhausted
     * retry count, the worker being restarted mid-sync.
     *
     * None of that is evidence the *connection* is broken, so it must not be
     * charged to the connection's budget of scheduled retries. That budget is
     * what keeps it in the scheduled rotation at all, and spending it here means
     * spending it on our own infrastructure.
     *
     * Note the guard makes this at most one increment per connection lifetime -
     * a second out-of-band death finds the connection already in Error and does
     * nothing - so removing it is a small correction, not a fix for a runaway
     * counter. It closes the one route that could reach the ceiling this way:
     * a reconnect that left the counter at MAX - 1 (see AuthorizationController)
     * followed by a single job death.
     */
    public function failed(?\Throwable $e): void
    {
        $connection = $this->bankingConnection->fresh();

        if (! $connection) {
            return;
        }

        // Recorded before the status guards, not after them. handle() owns every
        // other logSyncAttempt call and an out-of-band death skips all of them, so
        // this is the connection's only trace of the most common way this job dies
        // - and the deaths that repeat are exactly the ones the guards drop. The
        // connection this was written for is already parked in Error and stays
        // there: 68 failed jobs against 3 sync-log rows, and logging after the
        // guard would have added none of the missing 65.
        //
        // Only for a death handle() did not already record, though: a failure it
        // classified is in the table with its duration and its real error, and
        // repeating it here as `job_died_outside_handle` both doubles the row and
        // misattributes the cause.
        if (! $this->alreadyRecordedThisAttempt($connection)) {
            $this->logSyncAttempt(
                $connection,
                BankingSyncLogStatus::Failed,
                startTime: null,
                error: $e,
                metadata: ['reason' => 'job_died_outside_handle'],
            );
        }

        if ($this->psuHeaders !== null || $connection->status === BankingConnectionStatus::Error || ! $this->isSyncableStatus($connection)) {
            return;
        }

        $connection->update([
            'status' => BankingConnectionStatus::Error,
            // Every message written here describes an out-of-band death, so the
            // generic "an unexpected error occurred, please try again" was pushing
            // our own infrastructure onto the user. The next scheduled cycle picks
            // the connection back up on its own.
            'error_message' => __('The sync did not finish. We will try again later.'),
        ]);
    }

    /**
     * Whether the attempt that just died already recorded its own failure.
     *
     * It cannot be answered with a flag on the job: the queue unserializes a
     * fresh instance of this class to call failed() on, so nothing handle() set
     * survives the trip. The row it left behind does, and an in-band failure
     * writes one moments before rethrowing - which is what brings us here - so a
     * failed row for this same attempt, seconds old, is that row and not another
     * cycle's. Scheduled cycles are hours apart, so there is nothing else it
     * could be.
     */
    private function alreadyRecordedThisAttempt(BankingConnection $connection): bool
    {
        return $connection->syncLogs()
            ->where('status', BankingSyncLogStatus::Failed)
            ->where('attempt', $this->attempts())
            ->where('created_at', '>=', now()->subMinute())
            ->exists();
    }

    /**
     * Mark the connection as expired and hand it to the user to reconnect.
     *
     * Reached both when the stored consent window lapses and when the provider
     * reports the session itself has expired mid-sync. Either way it is an
     * expected lifecycle event, not a failure to report.
     */
    private function markExpired(BankingConnection $connection, float $startTime): void
    {
        $this->requireUserAction($connection, BankingConnectionActionReason::ConsentExpired);
        Log::info('Banking connection expired, skipping sync', ['connection_id' => $connection->id]);

        $this->logSyncAttempt($connection, BankingSyncLogStatus::Skipped, $startTime, metadata: ['reason' => 'expired']);
    }

    /**
     * The provider rejected our credentials: no retry will fix that, so the
     * connection leaves the scheduled rotation (budget + 1) and goes to the user.
     */
    private function handlePermanentError(BankingConnection $connection, \Throwable $e): void
    {
        $this->requireUserAction($connection, BankingConnectionActionReason::AuthFailed, [
            'error_message' => $this->friendlyErrorMessage($e),
            'consecutive_sync_failures' => self::MAX_SCHEDULED_RETRIES + 1,
        ]);

        $this->fail($e);

        throw $e;
    }

    /**
     * Handle temporary errors that may resolve on retry.
     *
     * A provider outage must not spend the connection's budget of scheduled
     * retries: MAX_SCHEDULED_RETRIES failures drop it out of every future
     * scheduled sync, silently and with no way back other than reconnecting.
     * Reaching that state because the bank was down for three cycles is the
     * wrong trade, so a classified-transient failure surfaces on the
     * connection without moving the counter, and never reaches the user.
     *
     * Any other failure spends one retry, and the one that spends the last
     * hands the connection to the user to fix. So does a bank that has kept
     * rejecting the connection for over a day, without spending the budget.
     *
     * ponytail: a provider that is down forever is then retried forever. That
     * costs one job per cycle and shows up as a repeating warning; add a cap
     * if the retries ever become expensive.
     */
    private function handleTemporaryError(BankingConnection $connection, \Throwable $e): void
    {
        $isFinalAttempt = $this->attempts() >= $this->tries;

        if ($isFinalAttempt) {
            $this->recordTemporaryError($connection, $e);
        }

        throw $e;
    }

    private function recordTemporaryError(BankingConnection $connection, \Throwable $e): void
    {
        $isTransient = $this->isNotTheUsersToFix($e);
        $failures = $isTransient
            ? $connection->consecutive_sync_failures
            : $connection->consecutive_sync_failures + 1;

        $attributes = [
            'error_message' => $this->friendlyErrorMessage($e),
            'consecutive_sync_failures' => $failures,
        ];

        if (! $isTransient && $failures >= self::MAX_SCHEDULED_RETRIES) {
            $this->requireUserAction($connection, BankingConnectionActionReason::SyncKeepsFailing, $attributes);

            return;
        }

        if ($this->bankKeepsRejecting($connection, $e)) {
            $this->requireUserAction($connection, BankingConnectionActionReason::BankKeepsRejecting, $attributes);

            return;
        }

        $connection->update([...$attributes, 'status' => BankingConnectionStatus::Error]);
    }

    /**
     * An Enable Banking connection whose bank has answered `ASPSP_ERROR` for
     * over a day. Most of those clear within a cycle or two, which is why they
     * are transient; one that outlives a day is the session we hold with that
     * bank being stuck while its other customers sync fine, and only
     * reconnecting replaces it. The connection stays in the scheduled syncs
     * (see {@see BankingConnectionActionReason::leavesScheduledRotation()}), so
     * a bank that recovers first brings it back on its own.
     *
     * A connection already waiting on the user keeps the reason it has: one
     * parked for its credentials or out of retries stays parked, and one
     * already flagged for this is not written again every cycle.
     */
    private function bankKeepsRejecting(BankingConnection $connection, \Throwable $e): bool
    {
        return $e instanceof TransientBankingProviderException
            && $e->isBankConnectorFailure()
            && $connection->isEnableBanking()
            && $connection->broken_at?->lte(now()->subDay()) === true
            && ! $connection->requiresUserAction();
    }

    /**
     * Hand the connection to its owner: the single point every path that
     * gives up on a connection goes through, so each one ends in the same
     * state and the same notices.
     *
     * @param  array<string, mixed>  $attributes
     */
    private function requireUserAction(
        BankingConnection $connection,
        BankingConnectionActionReason $reason,
        array $attributes = [],
    ): void {
        app(RequireUserAction::class)->handle($connection, $reason, $attributes);
    }

    /**
     * Whether the connection status allows syncing.
     * Allows both Active and Error (for auto-retry from scheduled runs).
     */
    private function isSyncableStatus(BankingConnection $connection): bool
    {
        return in_array($connection->status, [
            BankingConnectionStatus::Active,
            BankingConnectionStatus::Error,
        ]);
    }

    private function setSentryContext(BankingConnection $connection): void
    {
        configureScope(function (Scope $scope) use ($connection): void {
            $scope->setTag('banking_connection_id', (string) $connection->id);
            $scope->setContext('banking_connection', [
                'id' => $connection->id,
                'provider' => $connection->provider->value,
                'status' => $connection->status->value,
            ]);

            if ($connection->user === null) {
                return;
            }

            $scope->setUser([
                'id' => (string) $connection->user->getAuthIdentifier(),
                'email' => $connection->user->email,
            ]);
        });
    }

    /**
     * Why the connection's owner rules this sync out, if they do: the user is
     * gone, or their plan leaves the connection out (a bank on the latam plan).
     * The scheduled sweep already leaves the second kind out; this catches
     * every other way a sync gets dispatched.
     */
    private function ownerSkipReason(BankingConnection $connection): ?string
    {
        if (! $connection->user) {
            return 'deleted_user';
        }

        if ($connection->isOffOwnersPlan()) {
            return 'not_on_plan';
        }

        return null;
    }

    /**
     * @param  float|null  $startTime  Null when the caller never got to start a
     *                                 timer, so the duration is genuinely unknown
     *                                 rather than zero.
     */
    private function logSyncAttempt(
        BankingConnection $connection,
        BankingSyncLogStatus $status,
        ?float $startTime,
        ?\Throwable $error = null,
        ?array $metadata = null,
    ): void {
        BankingSyncLog::create([
            'banking_connection_id' => $connection->id,
            'status' => $status,
            'attempt' => $this->attempts(),
            'error_message' => $error?->getMessage(),
            'error_class' => $error ? get_class($error) : null,
            'duration_ms' => $startTime === null
                ? null
                : (int) round((microtime(true) - $startTime) * 1000),
            // On every row, including the ones that carry nothing else, so the
            // trigger can be counted without a join or a null branch.
            'metadata' => ['trigger' => $this->trigger->value, ...($metadata ?? [])],
            'created_at' => now(),
        ]);
    }

    /**
     * Everything worth knowing about a failed sync, shared by the warning that
     * reaches Sentry and the sync-log row that stays in the database.
     *
     * @return array<string, mixed>
     */
    private function failureContext(BankingConnection $connection, \Throwable $e): array
    {
        $context = [
            ...$connection->logContext(),
            'operation' => $e instanceof CarriesBankingOperation ? $e->operation : null,
            'error' => $e->getMessage(),
            'error_class' => $e::class,
            'attempt' => $this->attempts(),
        ];

        if ($e instanceof TransientBankingProviderException) {
            $context['provider'] = $e->provider;
            $context['provider_code'] = $e->providerCode;
        }

        return [...$context, ...$this->responseContext($e)];
    }

    /**
     * What the provider actually replied, for the failures that got a reply.
     *
     * @return array<string, mixed>
     */
    private function responseContext(\Throwable $e): array
    {
        $failure = $this->requestFailure($e);

        if ($failure === null) {
            return [];
        }

        return [
            'status_code' => $failure->response->status(),
            // Error bodies only - a RequestException never carries a successful
            // payload - and truncated, so that a provider which starts answering
            // with account data on an error status cannot empty it into the logs.
            'response_body' => Str::limit($failure->response->body(), 500),
            'rate_limit_headers' => $this->rateLimitHeaders($failure->response),
            'request_window' => $this->requestWindow($failure->response),
        ];
    }

    /**
     * The date range the failed call asked the bank for.
     *
     * The one fact this record was missing. A bank connector answers "Unknown
     * error" and nothing else, so a run dying because the window was too wide
     * looked exactly like a flaky bank - which is how one account went 75 days
     * importing nothing before anyone could tell the two apart.
     *
     * @return array<string, string>
     */
    private function requestWindow(Response $response): array
    {
        parse_str($response->effectiveUri()?->getQuery() ?? '', $query);

        $window = [];

        foreach (self::LOGGED_QUERY_PARAMS as $name) {
            $value = $query[$name] ?? null;

            if (is_string($value) && $value !== '') {
                $window[$name] = $value;
            }
        }

        return $window;
    }

    /**
     * The HTTP failure behind an exception, whether it is the exception itself
     * or the one the provider wrapped.
     */
    private function requestFailure(\Throwable $e): ?RequestException
    {
        if ($e instanceof RequestException) {
            return $e;
        }

        $previous = $e->getPrevious();

        return $previous instanceof RequestException ? $previous : null;
    }

    /**
     * The provider's own account of the limit it is enforcing.
     *
     * Allow-listed rather than dumped wholesale: response headers are the one
     * place a token or a cookie could ride along into a log this project keeps
     * in public.
     *
     * @return array<string, string>
     */
    private function rateLimitHeaders(Response $response): array
    {
        $headers = [];

        foreach (self::RATE_LIMIT_HEADERS as $name) {
            $value = $response->header($name);

            if ($value !== '') {
                $headers[$name] = $value;
            }
        }

        return $headers;
    }

    private function friendlyErrorMessage(\Throwable $e): string
    {
        if ($this->isNotTheUsersToFix($e)) {
            return __('The bank provider is temporarily unavailable. We will try syncing again later.');
        }

        if ($e instanceof RequestException) {
            $status = $e->response->status();

            return match (true) {
                $status === 429 => __('Rate limit exceeded. Please wait a few minutes and try again.'),
                $status === 401 || $status === 403 => __('Authentication failed. Your credentials may have expired or been revoked.'),
                $status >= 500 => __('The provider is experiencing issues. Please try again later.'),
                default => __('Failed to sync with the provider. Please try again later.'),
            };
        }

        return __('An unexpected error occurred during sync. Please try again later.');
    }

    private function isRateLimitError(\Throwable $e): bool
    {
        return $e instanceof RequestException && $e->response->status() === 429;
    }

    /**
     * Persist a backoff window so the scheduler stops re-dispatching
     * the same connection until the provider quota resets.
     *
     * This is the only failure path that records a message while leaving the
     * status Active, and the connections page relies on that: an active,
     * never-synced connection carrying a message is rendered as waiting for the
     * bank, with copy that names a rate limit. A second path that stored a
     * message without flipping the status would tell users the wrong story.
     *
     * @param  array<string, mixed>  $context
     */
    private function applyRateLimitBackoff(BankingConnection $connection, \Throwable $e, array $context): void
    {
        $until = $this->resolveRateLimitBackoffUntil($e);

        $connection->update([
            'rate_limited_until' => $until,
            'error_message' => $this->friendlyErrorMessage($e),
        ]);

        // The line above this one only fires on the final attempt, so for a rate
        // limit this is usually the only record that reaches the logs. It carries
        // the full context for that reason.
        Log::warning('Banking connection rate limited, backing off', [
            ...$context,
            'rate_limited_until' => $until->toIso8601String(),
        ]);
    }

    private function resolveRateLimitBackoffUntil(\Throwable $e): Carbon
    {
        if (! $e instanceof RequestException) {
            return $this->backoffUntil(null, '');
        }

        $body = $e->response->json();

        return $this->backoffUntil(
            $e->response->header('Retry-After'),
            is_array($body) ? (string) ($body['message'] ?? '') : '',
        );
    }

    /**
     * The backoff a *successful* run still has to carry, because the provider
     * rate limited the balance call after the transactions had already been
     * persisted. Null on every other run, which is what clears an old backoff.
     *
     * The exception cannot travel in the metadata - it is persisted as JSON on
     * the sync log - so the syncer reports the two facts the policy keys on.
     *
     * @param  array<string, mixed>  $metadata
     */
    private function balanceRateLimitBackoff(BankingConnection $connection, array $metadata): ?Carbon
    {
        $rateLimit = $metadata['balance_rate_limit'] ?? null;

        if (! is_array($rateLimit)) {
            return null;
        }

        $retryAfter = $rateLimit['retry_after'] ?? null;
        $message = (string) ($rateLimit['message'] ?? '');
        $until = $this->backoffUntil(is_string($retryAfter) ? $retryAfter : null, $message);

        // Same message as the failed-run path, which is what these get searched
        // for. It carries what the failed path reads off the response - which of
        // the two limits this is, and whether the wait is the provider's or our
        // default - under different keys, because here they come from the
        // metadata rather than from a response this class never sees.
        Log::warning('Banking connection rate limited, backing off', [
            ...$connection->logContext(),
            'operation' => 'balances',
            'status_code' => 429,
            'provider_message' => $message,
            'retry_after' => $retryAfter,
            'rate_limited_until' => $until->toIso8601String(),
            'run_recorded_as' => BankingSyncLogStatus::Success->value,
        ]);

        return $until;
    }

    /**
     * How long to stop asking the provider for, given what its 429 said.
     *
     * Shared by the failed run, which still has the exception in hand, and the
     * run that succeeded with only its balance call rate limited, which has the
     * JSON-safe facts the syncer put in the metadata.
     */
    private function backoffUntil(?string $retryAfter, string $message): Carbon
    {
        $now = now();

        if (is_numeric($retryAfter) && (int) $retryAfter > 0) {
            return $now->copy()->addSeconds((int) $retryAfter);
        }

        if ($this->isExhaustedAccessAllowance($message)) {
            return $now->copy()->utc()->addDay()->startOfDay();
        }

        // Default: back off one hour for a burst limit we know nothing else about.
        return $now->copy()->addHour();
    }

    /**
     * Whether the provider is reporting a spent allowance rather than a burst.
     *
     * PSD2 budgets unattended access per consent per day, so these do not come back
     * in an hour - they come back when the day does. Matched on the wordings the
     * banks actually send, counted over 45 days of banking_sync_logs: "[HUB046]
     * Allowed number of accesses exceeded for consent." (234), "Access exceeded"
     * (94), "Maximum daily access exceeded" (48), "The access on the account has
     * been exceeding the consented multiplicity per day." (37), "Daily PSU not
     * present consultation limit has been exceeded" (11), and a localised pair,
     * "CLO03941 - Operación no disponible. Has superado el número máximo de
     * accesos." (4) plus its Catalan twin (1).
     *
     * ponytail: prose matching, because there is nothing better to key on -
     * detail.error_name is `RateLimitException` for a spent daily allowance and for
     * a plain burst alike. If Enable Banking ever separates the two, key on that.
     * Note error_message only holds the first 120 bytes of the body, so a future
     * attempt at a structured field has to start by logging the whole thing.
     */
    private function isExhaustedAccessAllowance(string $message): bool
    {
        return Str::contains($message, [
            'daily',
            'access exceeded',
            'accesses exceeded',
            'exceeding the consented',
            'máximo de accesos',
            'màxim d’accessos',
        ], ignoreCase: true);
    }

    /**
     * A failure on the provider's side or ours, which nothing the user does
     * would fix: it keeps the connection in the scheduled rotation without
     * spending its retries, and never reaches the user.
     *
     * Our own credentials being rejected belongs here too, even though it is
     * reported where a provider outage is not: telling every Enable Banking
     * user to reconnect over a key of ours would not bring a single one back.
     */
    private function isNotTheUsersToFix(\Throwable $e): bool
    {
        return $e instanceof TransientBankingProviderException
            || $e instanceof EnableBankingAppAuthenticationException;
    }

    private function isAuthError(\Throwable $e): bool
    {
        return $e instanceof RequestException
            && in_array($e->response->status(), [401, 403]);
    }
}
