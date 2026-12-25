<?php

namespace App\Models;

use App\Enums\BankingConnectionActionReason;
use App\Enums\BankingConnectionStatus;
use App\Enums\BankingConnectionUserAction;
use App\Enums\BankingProvider;
use App\Enums\PlanFeature;
use App\Jobs\SyncBankingConnectionJob;
use App\Models\Concerns\BelongsToSpace;
use App\Services\Banking\Formatters\AccountNameFormatter;
use Carbon\Carbon;
use Carbon\CarbonInterface;
use Database\Factories\BankingConnectionFactory;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Factories\HasFactory;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;
use Illuminate\Database\Eloquent\Relations\HasMany;
use Illuminate\Database\Eloquent\Relations\HasOne;
use Illuminate\Database\Eloquent\SoftDeletes;
use Illuminate\Database\Query\Builder as QueryBuilder;

/**
 * @property bool $has_pending_accounts
 * @property bool $can_sync_manually
 * @property bool $is_beta
 * @property Carbon|null $next_sync_attempt_at
 * @property bool $requires_action
 * @property string|null $action_reason
 * @property string|null $required_action
 * @property string|null $aspsp_name
 * @property string|null $aspsp_country
 * @property BankingProvider $provider
 * @property BankingConnectionStatus $status
 * @property Carbon|null $valid_until
 * @property Carbon|null $last_synced_at
 * @property Carbon|null $ledger_synced_until
 * @property Carbon|null $bank_transactions_email_cutoff_at
 * @property Carbon|null $rate_limited_until
 * @property int $consecutive_sync_failures
 * @property Carbon|null $broken_at
 * @property BankingConnectionActionReason|null $action_required_reason
 * @property array<int, array<string, mixed>>|null $pending_accounts_data
 */
class BankingConnection extends Model
{
    /** @use HasFactory<BankingConnectionFactory> */
    use BelongsToSpace, HasFactory, HasUuids, SoftDeletes;

    /**
     * How many days before `valid_until` the consent counts as expiring soon:
     * the window in which we warn the user by email and offer an early renewal,
     * so a consent never lapses into days of broken syncing.
     */
    public const EXPIRY_WARNING_DAYS = 7;

    /**
     * How long a broken connection the user started reconnecting may stay
     * Pending before it counts as broken again: long enough to finish at the
     * bank, short enough that leaving halfway does not pass for reconnected.
     * Nothing else writes a Pending connection, so `updated_at` is when the
     * reconnect started.
     */
    public const ABANDONED_RECONNECT_GRACE_MINUTES = 5;

    protected $fillable = [
        'user_id',
        'space_id',
        'provider',
        'authorization_id',
        'state_token',
        'session_id',
        'aspsp_name',
        'aspsp_country',
        'aspsp_logo',
        'status',
        'valid_until',
        'last_synced_at',
        'ledger_synced_until',
        'bank_transactions_email_cutoff_at',
        'error_message',
        'rate_limited_until',
        'consecutive_sync_failures',
        'broken_at',
        'action_required_reason',
        'pending_accounts_data',
        'api_token',
        'api_secret',
    ];

    protected $hidden = [
        'space_id',
        'api_token',
        'api_secret',
        'pending_accounts_data',
        'authorization_id',
        'state_token',
        'session_id',
        // Superseded by `isBeta()`; kept only until the column is dropped.
        'aspsp_beta',
        // Read through `actionRequiredReason()`, which also covers a lapsed
        // consent the sync has not flagged yet.
        'action_required_reason',
    ];

    /**
     * How this connection identifies itself in a log line.
     *
     * Which bank it is decides whether a wave of failures is one connector
     * misbehaving or the provider as a whole, and that is the first question
     * every sync investigation starts with.
     *
     * @return array<string, string|null>
     */
    public function logContext(): array
    {
        return [
            'connection_id' => $this->id,
            'aspsp_name' => $this->aspsp_name,
            'aspsp_country' => $this->aspsp_country,
        ];
    }

    /**
     * Whether this connection's bank is on our curated beta list.
     */
    public function isBeta(): bool
    {
        return $this->provider->isBetaBank((string) $this->aspsp_name, $this->aspsp_country);
    }

    /**
     * Stamp `broken_at` when the connection first stops working and clear it
     * once it syncs again. It is the clock the reconnect reminders run on, so
     * an Expired connection that turns Error (or back) keeps its first stamp,
     * and so does one the user started reconnecting and abandoned at the bank
     * (Pending): they have been without a sync since then either way.
     *
     * An Error is stamped on the first failed cycle, although the reminders
     * only pick it up once it needs the user (see {@see scopeRequiringUserAction()}):
     * the date in the email is when transactions stopped arriving, which is
     * what the user cares about.
     */
    protected static function booted(): void
    {
        static::saving(function (BankingConnection $connection): void {
            if (! $connection->isDirty('status')) {
                return;
            }

            if ($connection->isBroken()) {
                $connection->broken_at ??= now();
            } elseif ($connection->isActive()) {
                $connection->broken_at = null;
            }
        });
    }

    /**
     * Whether the status says the connection stopped working: its consent
     * expired or its syncs keep failing.
     */
    public function isBroken(): bool
    {
        return in_array($this->status, [BankingConnectionStatus::Expired, BankingConnectionStatus::Error], true);
    }

    protected function casts(): array
    {
        return [
            'provider' => BankingProvider::class,
            'status' => BankingConnectionStatus::class,
            'valid_until' => 'datetime',
            'last_synced_at' => 'datetime',
            'ledger_synced_until' => 'datetime',
            'bank_transactions_email_cutoff_at' => 'datetime',
            'rate_limited_until' => 'datetime',
            'broken_at' => 'datetime',
            'action_required_reason' => BankingConnectionActionReason::class,
            'pending_accounts_data' => 'array',
            'api_token' => 'encrypted',
            'api_secret' => 'encrypted',
        ];
    }

    /** @return BelongsTo<User, $this> */
    public function user(): BelongsTo
    {
        return $this->belongsTo(User::class);
    }

    /** @return HasMany<Account, $this> */
    public function accounts(): HasMany
    {
        return $this->hasMany(Account::class);
    }

    /** @return HasMany<BankingSyncLog, $this> */
    public function syncLogs(): HasMany
    {
        return $this->hasMany(BankingSyncLog::class);
    }

    /** @return HasOne<BankingSyncLog, $this> */
    public function latestSyncLog(): HasOne
    {
        return $this->hasOne(BankingSyncLog::class)->latestOfMany();
    }

    /**
     * Connections a scheduled sync should pick up: Active ones and Error ones
     * still inside their retry budget, with an unexpired consent, plus Active
     * Enable Banking ones whose consent ran out (the sync marks those expired),
     * all outside a rate-limit backoff and owned by a user that still exists.
     *
     * @param  Builder<BankingConnection>  $query
     * @return Builder<BankingConnection>
     */
    public function scopeEligibleForScheduledSync(Builder $query): Builder
    {
        return $query
            ->syncableState()
            ->where(function (Builder $query) {
                $query->whereNull('rate_limited_until')
                    ->orWhere('rate_limited_until', '<=', now());
            });
    }

    /**
     * The scheduled sweep's eligibility without its rate-limit backoff: what an
     * online sync from the user opening the app may reach, since the backoff
     * guards the background allowance an online fetch does not draw from.
     *
     * @param  Builder<BankingConnection>  $query
     * @return Builder<BankingConnection>
     */
    public function scopeSyncableState(Builder $query): Builder
    {
        return $query
            ->whereHas('user')
            ->where(function (Builder $query) {
                $query->where(function (Builder $query) {
                    $query->where(function (Builder $query) {
                        $query->where('status', BankingConnectionStatus::Active)
                            ->orWhere(function (Builder $query) {
                                $query->where('status', BankingConnectionStatus::Error)
                                    ->where('consecutive_sync_failures', '<', SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES);
                            });
                    })->where(function (Builder $query) {
                        $query->whereNull('valid_until')
                            ->orWhere('valid_until', '>', now());
                    });
                })->orWhere(fn (Builder $query) => $query->consentExpiredWhileActive());
            });
    }

    /**
     * Active Enable Banking connections whose consent has run out. They are still
     * dispatched so the sync job can mark them expired and tell the user; that
     * path never reaches the bank.
     *
     * @param  Builder<BankingConnection>  $query
     * @return Builder<BankingConnection>
     */
    public function scopeConsentExpiredWhileActive(Builder $query): Builder
    {
        return $query->where('provider', BankingProvider::EnableBanking)
            ->where('status', BankingConnectionStatus::Active)
            ->whereNotNull('valid_until')
            ->where('valid_until', '<=', now());
    }

    /**
     * Connections that stopped syncing until the user acts, the query twin of
     * {@see requiresUserAction()}: expired ones (flagged, or an Enable Banking
     * consent past its `valid_until` the sync has not flagged yet) and errored
     * ones out of their scheduled retry budget, which no scheduled sync picks
     * up again. `RequireUserAction` spends the budget of every connection it
     * hands to the user, except for a reason that keeps it in the scheduled
     * syncs (a bank that keeps rejecting it), which is read from the reason
     * itself. Any other errored connection still inside the budget is one our
     * retries are working on, and the user hears nothing about it.
     *
     * A broken connection the user started reconnecting (Pending, still
     * carrying its `broken_at`) and has not finished within
     * {@see ABANDONED_RECONNECT_GRACE_MINUTES} was left at the bank: no
     * callback ever comes for it and no sync picks it up, so it needs them as
     * much as before they clicked. A first connection is Pending too, but it
     * never broke, so it has no `broken_at` and stays out.
     *
     * @param  Builder<BankingConnection>  $query
     * @return Builder<BankingConnection>
     */
    public function scopeRequiringUserAction(Builder $query): Builder
    {
        return $query->where(function (Builder $query) {
            $query->where('status', BankingConnectionStatus::Expired)
                ->orWhere(function (Builder $query) {
                    $query->where('status', BankingConnectionStatus::Pending)
                        ->whereNotNull('broken_at')
                        ->where('updated_at', '<=', now()->subMinutes(self::ABANDONED_RECONNECT_GRACE_MINUTES));
                })
                ->orWhere(function (Builder $query) {
                    $query->where('provider', BankingProvider::EnableBanking)
                        ->whereIn('status', [BankingConnectionStatus::Active, BankingConnectionStatus::Error])
                        ->whereNotNull('valid_until')
                        ->where('valid_until', '<=', now());
                })
                ->orWhere(function (Builder $query) {
                    $query->where('status', BankingConnectionStatus::Error)
                        ->where(function (Builder $query) {
                            $query->where('consecutive_sync_failures', '>=', SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES)
                                ->orWhereIn('action_required_reason', array_map(fn (BankingConnectionActionReason $reason): string => $reason->value, BankingConnectionActionReason::stayingInScheduledRotation()));
                        });
                });
        });
    }

    /**
     * Whether the connection stopped syncing until its owner reconnects it or
     * updates its credentials. Must agree with {@see scopeRequiringUserAction()}.
     */
    public function requiresUserAction(): bool
    {
        return match ($this->status) {
            BankingConnectionStatus::Expired => true,
            BankingConnectionStatus::Error => $this->retryBudgetSpent() || $this->consentRanOut() || $this->flaggedWhileRetrying(),
            BankingConnectionStatus::Active => $this->consentRanOut(),
            BankingConnectionStatus::Pending => $this->reconnectAbandoned(),
            default => false,
        };
    }

    /**
     * Why the connection needs its owner, or null when it does not. The stored
     * reason is what the sync job recorded; a connection that broke before it
     * did (or a lapsed consent the sync has not flagged yet) gets the reason
     * its state implies, read the way the job writes it: an auth failure parks
     * the connection one past the budget.
     */
    public function actionRequiredReason(): ?BankingConnectionActionReason
    {
        if (! $this->requiresUserAction()) {
            return null;
        }

        if ($this->action_required_reason !== null) {
            return $this->action_required_reason;
        }

        if ($this->status !== BankingConnectionStatus::Error || $this->consentRanOut()) {
            return BankingConnectionActionReason::ConsentExpired;
        }

        return $this->consecutive_sync_failures > SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES
            ? BankingConnectionActionReason::AuthFailed
            : BankingConnectionActionReason::SyncKeepsFailing;
    }

    /**
     * What the user does to bring this connection back when it needs them.
     */
    public function userAction(): BankingConnectionUserAction
    {
        return BankingConnectionUserAction::for($this->provider);
    }

    /**
     * Handed to the user for a reason that keeps the scheduled retries going,
     * so it needs them with budget left.
     */
    private function flaggedWhileRetrying(): bool
    {
        return in_array($this->action_required_reason, BankingConnectionActionReason::stayingInScheduledRotation(), true);
    }

    /**
     * A reconnect of a broken connection left unfinished at the bank past its
     * grace (see {@see scopeRequiringUserAction()}).
     */
    private function reconnectAbandoned(): bool
    {
        return $this->broken_at !== null
            && $this->updated_at?->lte(now()->subMinutes(self::ABANDONED_RECONNECT_GRACE_MINUTES)) === true;
    }

    private function retryBudgetSpent(): bool
    {
        return $this->consecutive_sync_failures >= SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES;
    }

    /**
     * An Enable Banking consent at or past its `valid_until`.
     */
    private function consentRanOut(): bool
    {
        return $this->isEnableBanking()
            && $this->valid_until !== null
            && ! $this->valid_until->isFuture();
    }

    /**
     * Connections with no Active sibling for the same bank: the user has not
     * already replaced a broken connection by connecting the bank afresh.
     *
     * @param  Builder<BankingConnection>  $query
     * @return Builder<BankingConnection>
     */
    public function scopeWithoutActiveReplacement(Builder $query): Builder
    {
        return $query->whereNotExists(function (QueryBuilder $replacement) use ($query): void {
            $replacement->selectRaw('1')
                ->from('banking_connections as replacement')
                ->whereColumn('replacement.user_id', $query->qualifyColumn('user_id'))
                ->whereColumn('replacement.aspsp_name', $query->qualifyColumn('aspsp_name'))
                ->where('replacement.status', BankingConnectionStatus::Active->value)
                ->whereNull('replacement.deleted_at');
        });
    }

    /**
     * Connections the reconnect reminders are about: broken until the user acts
     * (see {@see scopeRequiringUserAction()}), not replaced by a fresh connection
     * to the same bank, and owned by someone who reads their mail. The shared
     * demo and press accounts are left out, and the subquery's own global scope
     * leaves out deleted users.
     *
     * @param  Builder<BankingConnection>  $query
     * @return Builder<BankingConnection>
     */
    public function scopeAwaitingReconnectReminder(Builder $query): Builder
    {
        return $query->requiringUserAction()
            ->withoutActiveReplacement()
            ->whereNotNull('broken_at')
            ->whereIn('user_id', User::query()->excludingSharedAccounts()->select('id'));
    }

    /**
     * Connections that have not synced successfully since $since. Never-synced
     * connections count as not synced.
     *
     * @param  Builder<BankingConnection>  $query
     * @return Builder<BankingConnection>
     */
    public function scopeNotSyncedSince(Builder $query, CarbonInterface $since): Builder
    {
        return $query->where(function (Builder $query) use ($since) {
            $query->whereNull('last_synced_at')
                ->orWhere('last_synced_at', '<', $since);
        });
    }

    public function isActive(): bool
    {
        return $this->status === BankingConnectionStatus::Active;
    }

    /**
     * Point the connection at a freshly authorized provider session.
     *
     * Reconnecting is the way out of a parked connection, so it has to hand back
     * the full retry budget. Carrying the old count over meant the first failure
     * after a reconnect could re-park it immediately, which is the state the user
     * just paid SCA to leave.
     *
     * @param  array<string, mixed>  $sessionData
     * @param  array<string, mixed>  $attributes
     */
    public function activateWithSession(array $sessionData, array $attributes = []): void
    {
        $this->update([
            'session_id' => $sessionData['session_id'],
            'status' => BankingConnectionStatus::Active,
            'valid_until' => $sessionData['access']['valid_until'] ?? null,
            'error_message' => null,
            'consecutive_sync_failures' => 0,
            'action_required_reason' => null,
            ...$attributes,
        ]);
    }

    /**
     * Whether the owner's paid plan leaves this connection out right now: a
     * bank through the aggregator, owned by someone paying the latam price,
     * or any connection of an owner who paused their plan. It is neither
     * synced nor reconnected; the direct integrations of the latam plan are.
     * A paused owner's connections stay open, and sync again once the pause
     * ends.
     *
     * Free users are not covered here: `banking:cancel-free-enablebanking`
     * closes their banks.
     */
    public function isOffOwnersPlan(): bool
    {
        if ($this->user?->hasPausedSubscription() === true) {
            return true;
        }

        return $this->provider->planFeature() === PlanFeature::BankAggregator
            && $this->user?->paysLatamPrice() === true;
    }

    public function isIndexaCapital(): bool
    {
        return $this->provider === BankingProvider::IndexaCapital;
    }

    public function isBinance(): bool
    {
        return $this->provider === BankingProvider::Binance;
    }

    public function isBitpanda(): bool
    {
        return $this->provider === BankingProvider::Bitpanda;
    }

    public function isCoinbase(): bool
    {
        return $this->provider === BankingProvider::Coinbase;
    }

    public function isEnableBanking(): bool
    {
        return $this->provider === BankingProvider::EnableBanking;
    }

    public function isInteractiveBrokers(): bool
    {
        return $this->provider === BankingProvider::InteractiveBrokers;
    }

    public function usesApiKey(): bool
    {
        return $this->provider->usesApiKey();
    }

    public function isWise(): bool
    {
        return $this->provider === BankingProvider::Wise;
    }

    public function hasPendingAccounts(): bool
    {
        return ! empty($this->pending_accounts_data);
    }

    /**
     * Pending accounts the user can actually map. Providers sometimes report accounts
     * without a uid (EnableBanking does it for some French cards); those can never be
     * synced, so offering them for mapping only produces a validation error.
     *
     * @return array<int, array<string, mixed>>
     */
    public function mappablePendingAccounts(): array
    {
        return array_values(array_filter(
            $this->pending_accounts_data ?? [],
            fn (array $account): bool => ! empty($account['uid']),
        ));
    }

    /**
     * Names of the pending accounts left out of the mapping screen, so the user is told
     * why an account they can see in their bank never shows up here.
     *
     * @return array<int, string>
     */
    public function unmappablePendingAccountNames(): array
    {
        return array_values(array_map(
            fn (array $account): string => AccountNameFormatter::format($account, __('Bank Account')),
            array_filter(
                $this->pending_accounts_data ?? [],
                fn (array $account): bool => empty($account['uid']),
            ),
        ));
    }

    public function isExpired(): bool
    {
        return $this->status === BankingConnectionStatus::Expired
            || ($this->valid_until && $this->valid_until->isPast());
    }

    /**
     * Whether the consent is close enough to running out that the user should
     * renew it now, before syncing breaks. Only EnableBanking connections carry
     * a `valid_until`, so nothing else is ever expiring soon.
     */
    public function isExpiringSoon(): bool
    {
        return $this->valid_until !== null
            && ! $this->isExpired()
            && $this->valid_until->isBefore(now()->addDays(self::EXPIRY_WARNING_DAYS));
    }

    public function isRateLimited(): bool
    {
        return $this->rate_limited_until !== null
            && $this->rate_limited_until->isFuture();
    }
}
