<?php

namespace App\Services\Banking\Sync;

use App\Contracts\BankingProviderInterface;
use App\Enums\BankingSyncLogStatus;
use App\Enums\BankingSyncTrigger;
use App\Enums\TransactionSource;
use App\Exceptions\Banking\CarriesBankingOperation;
use App\Exceptions\Banking\EnableBankingAppAuthenticationException;
use App\Exceptions\Banking\ExpiredBankingSessionException;
use App\Exceptions\Banking\InaccessibleBankAccountException;
use App\Exceptions\Banking\TransientBankingProviderException;
use App\Exceptions\Banking\WrongTransactionsPeriodException;
use App\Jobs\SendDailyBankTransactionsSyncedEmailJob;
use App\Models\Account;
use App\Models\BankingConnection;
use App\Models\BankingSyncLog;
use App\Services\Banking\BalanceSyncService;
use App\Services\Banking\TransactionSyncService;
use Carbon\Carbon;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Relations\HasMany;
use Illuminate\Http\Client\RequestException;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Str;

class EnableBankingSyncer extends AbstractBankingConnectionSyncer
{
    /**
     * Days of already-synced history re-requested on every sync. Banks post
     * transactions with retroactive value dates, so starting exactly at the
     * watermark would silently miss them.
     */
    private const int WATERMARK_OVERLAP_DAYS = 3;

    /**
     * Windows reaching further back than this still ask for the 'longest'
     * strategy. Banks refuse wide unattended windows, and the narrowing retry
     * that follows would skip the history in between for good.
     */
    private const int SHORT_WINDOW_DAYS = 90;

    /**
     * How many runs in a row may get nothing out of the bank (every balance
     * call refused, not one transaction) before the consent counts as dead.
     *
     * Eight is two days at the four scheduled runs a day. In December 2026, 25
     * Trade Republic consents stopped serving data after a two-day outage while
     * still answering the transactions call with an empty list, and they went
     * on reporting success for a week. A day of refused balances does happen to
     * a working consent, and a quiet account has nothing to import over a
     * weekend, so expiring after a single day would send users to reconnect
     * for nothing. Two days is short enough that a dead consent is caught
     * before the user notices the gap themselves.
     */
    private const int SILENT_RUNS_BEFORE_EXPIRING = 8;

    /**
     * How far back the runs of that streak may lie: the two days it spans,
     * with room for a run or two the schedule skipped.
     */
    private const int SILENT_STREAK_WINDOW_DAYS = 3;

    public function __construct(
        private TransactionSyncService $transactionSync,
        private BalanceSyncService $balanceSync,
        private BankingProviderInterface $provider,
    ) {}

    public function expires(): bool
    {
        return true;
    }

    public function sync(BankingConnection $connection, bool $isFirstSync): array
    {
        $transactionsPerBank = [];
        $balanceFailed = 0;
        $balanceRateLimitFailure = null;
        $transactionFailure = null;

        $accountsAttempted = 0;

        // chaperone() sets each account's bankingConnection to this instance,
        // so the transaction sync reads its country without a query per account.
        $connection->load(['accounts' => fn (HasMany $accounts) => $accounts->chaperone()->with('bank')]);
        $pageBudget = $this->pageBudget($connection);

        try {
            foreach ($connection->accounts as $account) {
                $created = 0;
                $accountsAttempted++;
                [$dateFrom, $dateTo, $strategy] = $this->resolveWindow($connection, $account, $isFirstSync);

                // Read before the balance sync below writes today's row.
                $owedBackfill = $this->owesHistoricalBalances($account, $isFirstSync);

                // Balances first, and deliberately so. The transactions call is
                // the paginated one: it is what spends the consent's metered
                // daily allowance, and it is what throws. A balance call queued
                // behind it is the call that never happens - Trade Republic made
                // 5,740 transaction requests in the week to 2026-08-21 and not
                // one balance request, because every run died paginating before
                // it got here. One request per account, taken while there is
                // still allowance left to take it with.
                $balanceSynced = $this->syncBalances($connection, $account, $balanceRateLimitFailure);

                if (! $balanceSynced) {
                    $balanceFailed++;
                }

                try {
                    $created = $this->transactionSync->sync($account, $dateFrom, $dateTo, $strategy, saveDailyBalances: ! $account->isLinked(), pageBudget: $pageBudget);
                } catch (ExpiredBankingSessionException $e) {
                    $this->unlinkAccountOutsideSession($connection, $account, $e);

                    continue;
                } catch (InaccessibleBankAccountException|WrongTransactionsPeriodException $e) {
                    // A single account the bank no longer exposes, or whose history
                    // window it refuses even after narrowing, must not break the
                    // whole connection sync. Skip it; the user can stop syncing it
                    // from the manage-accounts screen.
                    Log::warning('Skipping unsyncable EnableBanking account during sync', [
                        ...$connection->logContext(),
                        'account_id' => $account->id,
                        'reason' => $e::class,
                    ]);

                    continue;
                } catch (TransientBankingProviderException $e) {
                    $transactionFailure ??= $this->recordAccountTransactionFailure($connection, $account, $e);
                }

                $transactionsPerBank = $this->tally($transactionsPerBank, $account, $created);

                // Local arithmetic over the rows just imported, so unlike the
                // balance request itself this half has to follow them.
                $this->backfillHistoricalBalances($connection, $account, $owedBackfill && $balanceSynced);
            }
        } catch (\Throwable $e) {
            // A transactions call refused the way our own credentials would be
            // gets the same session check a balance call does, so a consent
            // revoked at the bank without saying so still reaches the user.
            $this->expireWhenSessionRefused($connection, $e);

            $this->logAbortedSync($connection, $e, [
                'accounts_attempted' => $accountsAttempted,
                'accounts_total' => $connection->accounts->count(),
                'transactions_synced' => array_sum($transactionsPerBank),
                'balance_failed' => $balanceFailed,
                'balance_rate_limited' => $balanceRateLimitFailure !== null,
            ]);

            throw $e;
        }

        // Report the failure only once every account has had its turn. The run
        // still fails, so the connection keeps its Error state, its retries and its
        // unset last_synced_at exactly as before - the one thing that changes is
        // that the accounts behind the failing one were attempted at all.
        //
        // Outside the try on purpose: by here nothing was aborted mid-run, every
        // account was attempted, and the per-account failure is already logged.
        if ($transactionFailure !== null) {
            // The balance rate limit has no channel here - the metadata only
            // travels on the success path - so a run that dies like this loses its
            // backoff and retries into an allowance it knows is spent. Throwing
            // the 429 instead would buy the backoff at the price of the sync log
            // blaming the balances endpoint for a run the transactions ended, so
            // the abort is recorded with `balance_rate_limited` and the next
            // attempt's own 429 is what applies the window.
            throw $transactionFailure;
        }

        $servedNothing = $this->servedNothing($connection, $balanceFailed, $balanceRateLimitFailure, array_sum($transactionsPerBank));

        if ($servedNothing) {
            $this->expireWhenConsentStoppedServing($connection);
        }

        $this->notifyRunCompleted($connection, $isFirstSync);

        return [
            'transactions_synced' => array_sum($transactionsPerBank),
            'transactions_per_bank' => $transactionsPerBank,
            'balance_failed' => $balanceFailed,
            'balance_rate_limit' => $this->rateLimitFacts($balanceRateLimitFailure),
            'served_nothing' => $servedNothing,
        ];
    }

    /**
     * Whether the run got nothing out of the bank: every linked account's
     * balance call failed and not one transaction came back.
     *
     * Only linked accounts are counted, because an unlinked one is never asked
     * for its balances and would otherwise pass for one the bank served. One
     * this run unlinked has already counted as a failure, hence the >=.
     *
     * A rate limit refuses the balance calls for a reason that is not the
     * consent's, so a run that hit one proves nothing either way.
     */
    private function servedNothing(BankingConnection $connection, int $balanceFailed, ?RequestException $balanceRateLimitFailure, int $transactionsSynced): bool
    {
        $linkedAccounts = $connection->accounts->whereNotNull('external_account_id')->count();

        return $balanceFailed > 0
            && $balanceFailed >= $linkedAccounts
            && $balanceRateLimitFailure === null
            && $transactionsSynced === 0;
    }

    /**
     * Expire a consent the bank has quietly stopped honouring, once this run is
     * the last of SILENT_RUNS_BEFORE_EXPIRING that got nothing out of it.
     *
     * Such a consent never says so: the balances call fails with an opaque
     * connector error and the transactions call returns an empty list, so the
     * run succeeds and the user is never asked to reconnect. A working consent
     * on a quiet account still serves its balances, which is what tells the
     * two apart.
     *
     * Only scheduled runs are counted, so the streak stays two days long
     * whatever the user does with the sync button; this run counts whatever
     * started it. A failed run breaks the streak, and so does a run logged
     * before `served_nothing` was recorded.
     *
     * So do a (re)connect and the expiry itself: the runs before either belong
     * to a consent the user has since replaced, and counting them would expire
     * a fresh one on its first quiet run. Runs older than the window are left
     * out for the same reason, should the schedule ever pause for days.
     */
    private function expireWhenConsentStoppedServing(BankingConnection $connection): void
    {
        $previousRuns = $connection->syncLogs()
            ->where('created_at', '>=', now()->subDays(self::SILENT_STREAK_WINDOW_DAYS))
            ->where(fn (Builder $runs) => $runs
                ->where(fn (Builder $scheduled) => $scheduled
                    ->where('status', '!=', BankingSyncLogStatus::Skipped)
                    ->where('metadata->trigger', BankingSyncTrigger::Scheduled->value))
                ->orWhereIn('metadata->trigger', [BankingSyncTrigger::Connect->value, BankingSyncTrigger::Reconnect->value])
                ->orWhere('metadata->reason', 'expired'))
            ->latest('created_at')
            ->limit(self::SILENT_RUNS_BEFORE_EXPIRING - 1)
            ->get();

        $silentStreak = $previousRuns->count() === self::SILENT_RUNS_BEFORE_EXPIRING - 1
            && $previousRuns->every(
                fn (BankingSyncLog $log): bool => $log->status === BankingSyncLogStatus::Success
                    && ($log->metadata['trigger'] ?? null) === BankingSyncTrigger::Scheduled->value
                    && ($log->metadata['served_nothing'] ?? false) === true
            );

        if (! $silentStreak) {
            return;
        }

        Log::warning('EnableBanking consent stopped serving data, expiring it', [
            ...$connection->logContext(),
            'silent_runs' => self::SILENT_RUNS_BEFORE_EXPIRING,
            'silent_since' => $previousRuns->last()?->created_at->toIso8601String(),
        ]);

        throw new ExpiredBankingSessionException(
            'EnableBanking served no balances and no transactions for '.self::SILENT_RUNS_BEFORE_EXPIRING.' runs in a row.',
        );
    }

    /**
     * Record what the run had already got done when it died.
     *
     * A throwing run returns no metadata, so "this connection imported six
     * transactions and then the rate limit killed the run" was until now only
     * reconstructable by lining up timestamps across two tables.
     *
     * @param  array<string, bool|int>  $progress
     */
    private function logAbortedSync(BankingConnection $connection, \Throwable $e, array $progress): void
    {
        // A consent that lapsed mid-run is a lifecycle event the job already
        // records, not a failure worth a second warning.
        if ($e instanceof ExpiredBankingSessionException) {
            return;
        }

        Log::warning('EnableBanking sync aborted mid-run', [
            ...$connection->logContext(),
            ...$progress,
            'operation' => $e instanceof CarriesBankingOperation ? $e->operation : null,
            'status_code' => $e instanceof RequestException ? $e->response->status() : null,
            'reason' => $e::class,
            'error' => $e->getMessage(),
        ]);
    }

    /**
     * The window to ask the bank for, and the strategy a window that wide needs.
     *
     * @return array{0: string, 1: string, 2: string|null}
     */
    private function resolveWindow(BankingConnection $connection, Account $account, bool $isFirstSync): array
    {
        // A previous run ran out of page budget partway down this account's
        // history. The provider serves pages newest-first, so picking up where
        // it stopped means ending the window there instead of at today - and
        // asking for the full history again, because the watermark the routine
        // window is built on has already moved past it.
        //
        // While it drains, the account's window ends in the past, so its newest
        // transactions wait for the backfill to finish - which is why a marker
        // that cannot contribute anything is dropped rather than resumed.
        // A --full resync is an explicit request to re-pull everything, so it
        // starts over rather than resuming.
        $resumeBefore = $this->resumePoint($account, $isFirstSync);

        if ($resumeBefore !== null) {
            $dateFrom = $this->resolveDateFrom($account, $resumeBefore, forceFullWindow: true);

            // Unless the full window has since closed over the marker: it moves
            // forward a day at a time, so a marker left alone for long enough
            // ends up before the start of the history we ask for and there is
            // nothing left to walk back to. Falling through to the routine
            // window is what keeps that from inverting into date_from > date_to;
            // the run that ends without being cut short clears the marker.
            if ($dateFrom < $resumeBefore) {
                return [$dateFrom, $resumeBefore, $this->strategyFor($dateFrom)];
            }
        }

        // A first sync on a connection that has synced before can only come from
        // the --full flag, an explicit request to re-pull the whole history.
        $forceFullWindow = $isFirstSync && $connection->last_synced_at !== null;

        $dateTo = now()->toDateString();
        $dateFrom = $this->resolveDateFrom($account, $dateTo, $forceFullWindow);

        return [$dateFrom, $dateTo, $this->strategyFor($dateFrom)];
    }

    /**
     * Where a run the page budget cut short left this account's history, or
     * null when picking it up is not worth a run.
     *
     * A marker whose span the account already holds is pure cost: the run
     * spends its whole budget on history dedup will throw away, and pays for it
     * with the recent transactions the resume window's end shuts out. Measured
     * over the 2026-08-22 cycles, this was every Trade Republic account that
     * had one - one of them re-requesting 282 days it held in full, at 10
     * requests a cycle, four cycles a day, moving the marker a single day each
     * time. Falling through to the routine window imports the recent
     * transactions again; the run that follows clears the marker itself, either
     * by finishing or by being cut short over ground it already covers.
     */
    private function resumePoint(Account $account, bool $isFirstSync): ?string
    {
        if ($isFirstSync) {
            return null;
        }

        $marker = $account->transactions_paginate_before?->toDateString();

        if ($marker === null || $account->hasSyncedTransactionsBefore($marker)) {
            return null;
        }

        return $marker;
    }

    /**
     * The strategy a window starting this far back needs, or null when it is
     * narrow enough to ask for plainly.
     */
    private function strategyFor(string $dateFrom): ?string
    {
        return $dateFrom < now()->subDays(self::SHORT_WINDOW_DAYS)->toDateString() ? 'longest' : null;
    }

    /**
     * How many transaction pages one account may cost this connection's bank,
     * from `config('banking.transaction_page_budget')`. PHP_INT_MAX is
     * unbudgeted, which is every bank that has not needed an entry.
     */
    private function pageBudget(BankingConnection $connection): int
    {
        $budgets = config('banking.transaction_page_budget');

        if (! is_array($budgets)) {
            return PHP_INT_MAX;
        }

        $budget = $budgets[$connection->aspsp_name ?? ''] ?? $budgets['default'] ?? null;

        return is_int($budget) && $budget > 0 ? $budget : PHP_INT_MAX;
    }

    /**
     * Note that the bank could not serve one account's transactions, and decide
     * whether the remaining accounts are still worth trying.
     *
     * A provider that never answered will not answer for the next account either,
     * and each further attempt costs the client's full timeout against the job's
     * 120s - a connection with 26 accounts already spends a minute on the happy
     * path. Only a reply that came back with a status says something about *this*
     * account: the ConnectionException path is the one that leaves statusCode null.
     */
    private function recordAccountTransactionFailure(BankingConnection $connection, Account $account, TransientBankingProviderException $e): TransientBankingProviderException
    {
        if ($e->statusCode === null) {
            throw $e;
        }

        Log::warning('EnableBanking transaction sync failed for one account, continuing', [
            ...$connection->logContext(),
            'account_id' => $account->id,
            'status_code' => $e->statusCode,
            'provider_code' => $e->providerCode,
            'operation' => $e->operation,
            'error' => $e->getMessage(),
        ]);

        return $e;
    }

    /**
     * Fetch one account's balances, tolerating a provider that will not serve them.
     *
     * `$rateLimitFailure` is filled in with the 429 when the provider rate limited
     * the call, so the caller can hand the job what its backoff policy needs.
     *
     * Arriving with it already filled in means an earlier account in the same run
     * was rate limited: the allowance is spent for the whole consent, so this call
     * is not made at all rather than burning what is left of it.
     *
     * @return bool Whether the balances were synced
     */
    private function syncBalances(BankingConnection $connection, Account $account, ?RequestException &$rateLimitFailure): bool
    {
        if ($rateLimitFailure !== null) {
            return false;
        }

        try {
            $this->balanceSync->sync($account);

            return true;
        } catch (\Throwable $e) {
            // An expired consent needs the user to reconnect, so it still has to
            // reach the job - unless only this account's uid is stale.
            if ($e instanceof ExpiredBankingSessionException) {
                $this->unlinkAccountOutsideSession($connection, $account, $e);

                return false;
            }

            $this->expireWhenSessionRefused($connection, $e);

            // A rate limit used to be rethrown so the job would apply the provider
            // backoff, which threw away a run whose transactions were already
            // persisted - and with them last_synced_at. The backoff is the part
            // worth keeping, so it is reported instead of thrown: without it the
            // remaining scheduled runs keep burning the daily allowance.
            if ($e instanceof RequestException && $e->response->status() === 429) {
                $rateLimitFailure = $e;
            }

            // No balance failure is worth losing the run over. Balances are a
            // nice-to-have next to the transactions we just persisted, and failing
            // here leaves last_synced_at unset.
            Log::warning('EnableBanking balance sync failed, continuing', [
                ...$connection->logContext(),
                'account_id' => $account->id,
                'operation' => 'balances',
                'reason' => $e::class,
                'status_code' => $e instanceof RequestException ? $e->response->status() : null,
                'rate_limited' => $rateLimitFailure !== null,
                'error' => $e->getMessage(),
            ]);

            return false;
        }
    }

    /**
     * Expire the connection when a balance or transactions call was refused
     * with an auth error and the session confirms the consent is gone.
     *
     * The provider already turns 401 EXPIRED_SESSION and CLOSED_SESSION into an
     * ExpiredBankingSessionException, and 403 PsuActionRequired into a transient
     * failure. Any other 401 or 403 used to be swallowed with every other
     * balance failure, which leaves a consent the bank no longer honours Active
     * for good: its transactions call answers with an empty list rather than an
     * error. A 403 can also be about one account alone, though, so the session
     * decides, and only a session read back as no longer AUTHORIZED expires the
     * connection. One that is still authorized, or could not be read, leaves the
     * refusal a warning; the silent-run streak catches it if it persists.
     *
     * Those refusals arrive as EnableBankingAppAuthenticationException, which
     * is the provider's best guess that our credentials were rejected. The
     * session lookup settles it: with our credentials broken it fails too, and
     * one that answers was refused on the user's side after all.
     */
    private function expireWhenSessionRefused(BankingConnection $connection, \Throwable $e): void
    {
        if (! $e instanceof EnableBankingAppAuthenticationException) {
            return;
        }

        $status = $this->sessionStatus($connection);

        if ($status === null || $status === 'AUTHORIZED') {
            return;
        }

        throw new ExpiredBankingSessionException(
            "EnableBanking refused the account {$e->operation} with {$e->statusCode} and the session is {$status}.",
            previous: $e,
        );
    }

    /**
     * The status Enable Banking reports for the connection's session, or null
     * when there is no session or it could not be read.
     */
    private function sessionStatus(BankingConnection $connection): ?string
    {
        if (! $connection->session_id) {
            return null;
        }

        try {
            return $this->provider->getSession($connection->session_id)['status'];
        } catch (\Throwable) {
            return null;
        }
    }

    /**
     * Unlink an account whose uid the connection's session does not cover, or
     * rethrow when the session itself is gone.
     *
     * EnableBanking answers a uid from an earlier, closed session with the same
     * 401 CLOSED_SESSION it gives for a closed session. After a reconnect that
     * leaves one account on its old uid (the bank no longer returns it), that one
     * account would otherwise expire the whole connection and the fresh session
     * it was just given. Unlinking it lets the sync skip it from now on, as it
     * skips any other unlinked account.
     */
    private function unlinkAccountOutsideSession(BankingConnection $connection, Account $account, ExpiredBankingSessionException $e): void
    {
        if (! $this->sessionServesWithout($connection, $account)) {
            throw $e;
        }

        $account->update(['external_account_id' => null]);

        Log::warning('Unlinked an EnableBanking account its session no longer covers', [
            ...$connection->logContext(),
            'account_id' => $account->id,
        ]);
    }

    /**
     * Whether the connection's session is still authorized and lists accounts,
     * none of them this one.
     */
    private function sessionServesWithout(BankingConnection $connection, Account $account): bool
    {
        if (! $connection->session_id) {
            return false;
        }

        // The shape is the provider's promise, not the bank's: a response that
        // breaks it is read like a failed lookup, so the connection expires as
        // it did before rather than failing the run from inside a catch.
        try {
            $session = $this->provider->getSession($connection->session_id);

            $uids = collect($session['accounts'])
                ->map(fn (mixed $sessionAccount): mixed => is_array($sessionAccount) ? ($sessionAccount['uid'] ?? null) : $sessionAccount)
                ->filter()
                ->all();

            return $session['status'] === 'AUTHORIZED'
                && $uids !== []
                && ! in_array($account->external_account_id, $uids, true);
        } catch (\Throwable) {
            return false;
        }
    }

    /**
     * What a completed run leaves behind: the cutoff that keeps the daily email
     * from reporting a whole imported history as today's news, or the email
     * itself on every run after that.
     */
    private function notifyRunCompleted(BankingConnection $connection, bool $isFirstSync): void
    {
        // A run still walking an account's history back is importing rows dated
        // months ago, and the daily email keys on when a row was written rather
        // than when it happened. Announcing those as today's news is the very
        // thing the cutoff exists to prevent, so it moves with the backfill and
        // the email waits until there is no history left owed.
        if ($isFirstSync || $this->isBackfillingHistory($connection)) {
            $connection->update(['bank_transactions_email_cutoff_at' => now()]);

            return;
        }

        if ($connection->user->canReceiveEmails()) {
            SendDailyBankTransactionsSyncedEmailJob::dispatch($connection->user, now()->toDateString());
        }
    }

    /**
     * Whether any of this connection's accounts still owes history to a run the
     * page budget cut short.
     */
    private function isBackfillingHistory(BankingConnection $connection): bool
    {
        return $connection->accounts->contains(
            fn (Account $account) => $account->transactions_paginate_before !== null
        );
    }

    /**
     * Whether this account is still owed the daily balances derived from its
     * transactions.
     *
     * Read before the balance sync writes today's row. The backfill used to be
     * spent on the first sync alone, which was safe while a refused balance call
     * discarded the whole run and left the next one a first sync too. Now that
     * the run is kept, an account that has never had a balance is still owed it;
     * the backfill only ever writes dates it has not written.
     *
     * A linked account's balances are its counterpart's, not its own.
     */
    private function owesHistoricalBalances(Account $account, bool $isFirstSync): bool
    {
        if ($account->isLinked()) {
            return false;
        }

        return $isFirstSync || $account->balances()->doesntExist();
    }

    /**
     * Fill in the days between the balance the bank reported and the
     * transactions just imported.
     *
     * Local arithmetic, so unlike the balance request itself this half has to
     * follow the transactions - and it is tolerated the same way, because it is
     * derived data. Letting it end the run would leave `last_synced_at` unset
     * over already-persisted transactions and charge the connection a strike
     * towards being dropped from the schedule for good.
     */
    private function backfillHistoricalBalances(BankingConnection $connection, Account $account, bool $owed): void
    {
        if (! $owed) {
            return;
        }

        try {
            $this->balanceSync->calculateHistoricalBalances($account);
        } catch (\Throwable $e) {
            Log::warning('EnableBanking historical balance backfill failed, continuing', [
                ...$connection->logContext(),
                'account_id' => $account->id,
                'error' => $e->getMessage(),
            ]);
        }
    }

    /**
     * Tally what one account imported, under the bank it came from.
     *
     * @param  array<string, int>  $transactionsPerBank
     * @return array<string, int>
     */
    private function tally(array $transactionsPerBank, Account $account, int $created): array
    {
        if ($created <= 0) {
            return $transactionsPerBank;
        }

        $bankName = $account->bank->name ?? __('Unknown Bank');
        $transactionsPerBank[$bankName] = ($transactionsPerBank[$bankName] ?? 0) + $created;

        return $transactionsPerBank;
    }

    /**
     * What the provider's 429 said, in the JSON-safe shape the job's backoff
     * policy reads - the exception itself cannot go in the metadata, which is
     * persisted as JSON on the sync log. Null when no balance call was limited.
     *
     * @return array{retry_after: string|null, message: string}|null
     */
    private function rateLimitFacts(?RequestException $e): ?array
    {
        if ($e === null) {
            return null;
        }

        $body = $e->response->json();

        return [
            'retry_after' => $e->response->header('Retry-After') ?: null,
            // Capped like the response body the job logs: a provider that answers
            // an error with something enormous must not empty it into the row.
            'message' => is_array($body) ? Str::limit((string) ($body['message'] ?? ''), 500) : '',
        ];
    }

    /**
     * Start of the window to fetch for an account: just before the last
     * transaction the bank sent us, or a year back when it never sent one.
     *
     * Asking for what came after the watermark is what keeps a routine sync to
     * a handful of days. Re-paginating a year on every scheduled run is what
     * trips the provider's rate limit.
     */
    private function resolveDateFrom(Account $account, string $dateTo, bool $forceFullWindow): string
    {
        // Only bank-sourced rows move the watermark: a manual or imported
        // transaction dated later would shrink the window and skip bank history
        // for good. Trashed rows still count, because the dedup that follows
        // sees them too and would re-import nothing anyway.
        //
        // A row the user moved to another day reads back at the date the bank
        // gave it, for the same reason: moving a payroll from the 27th to the 1st
        // would otherwise advance the window five days and lose the bank rows in
        // between that the bank had not delivered yet.
        $watermark = $forceFullWindow ? null : $account->transactions()
            ->withTrashed()
            ->where('source', TransactionSource::EnableBanking)
            ->max(DB::raw('COALESCE(source_date, transaction_date)'));

        if (! $watermark) {
            return now()->subYear()->toDateString();
        }

        $watermarkDate = Carbon::parse($watermark);

        // Future-dated rows (standing orders) must not push the window past
        // today, but the overlap applies either way.
        $start = $watermarkDate->toDateString() > $dateTo ? now() : $watermarkDate;

        return $start->copy()->subDays(self::WATERMARK_OVERLAP_DAYS)->toDateString();
    }
}
