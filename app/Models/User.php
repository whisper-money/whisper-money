<?php

namespace App\Models;

use App\Enums\DripEmailType;
use App\Enums\PaywallGate;
use App\Enums\PlanFeature;
use App\Enums\TransactionSource;
use App\Models\Concerns\HasPrefixedApiTokens;
use App\Models\Subscription as PausableSubscription;
use App\Notifications\VerifyEmailNotification;
use App\Services\FormatLocaleOptions;
use App\Services\Subscriptions\SubscribedPlan;
use App\Support\PriceTiers;
use Carbon\Carbon;
use Carbon\CarbonInterface;
use Database\Factories\UserFactory;
use DateTimeZone;
use Exception;
use Illuminate\Contracts\Auth\MustVerifyEmail;
use Illuminate\Contracts\Translation\HasLocalePreference;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Collection;
use Illuminate\Database\Eloquent\Concerns\HasUuids;
use Illuminate\Database\Eloquent\Factories\HasFactory;
use Illuminate\Database\Eloquent\Relations\BelongsTo;
use Illuminate\Database\Eloquent\Relations\BelongsToMany;
use Illuminate\Database\Eloquent\Relations\HasMany;
use Illuminate\Database\Eloquent\Relations\HasOne;
use Illuminate\Database\Eloquent\SoftDeletes;
use Illuminate\Foundation\Auth\User as Authenticatable;
use Illuminate\Notifications\Notifiable;
use Illuminate\Notifications\Notification;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Str;
use Laravel\Cashier\Billable;
use Laravel\Cashier\Cashier;
use Laravel\Cashier\Subscription;
use Laravel\Fortify\TwoFactorAuthenticatable;
use Laravel\Pennant\Concerns\HasFeatures;
use Stripe\Subscription as StripeSubscription;

/**
 * @property ?Carbon $last_logged_in_at
 * @property ?Carbon $last_active_at
 * @property ?Carbon $transactions_last_visited_at
 * @property ?Carbon $ai_consent_prompt_dismissed_at
 * @property ?Carbon $uncategorized_prompt_snoozed_until
 * @property ?Carbon $dashboard_setup_dismissed_at
 * @property ?Carbon $ai_connector_notice_dismissed_at
 * @property ?Carbon $second_offer_shown_at
 * @property ?string $trial_banner_dismissed_for
 * @property ?Carbon $retention_coupon_redeemed_at
 * @property ?Carbon $trial_extended_at
 * @property int $achievements_count
 * @property int $visit_streak
 * @property int $longest_visit_streak
 * @property int $visit_week_streak
 * @property int $longest_visit_week_streak
 * @property ?Carbon $onboarded_at
 * @property ?array<string, mixed> $onboarding_answers
 * @property ?string $price_arm
 * @property ?string $signup_plan
 * @property ?string $default_dashboard_id
 */
class User extends Authenticatable implements HasLocalePreference, MustVerifyEmail
{
    /** @use HasFactory<UserFactory> */
    use Billable, HasFactory, HasFeatures, HasPrefixedApiTokens, HasUuids, Notifiable, SoftDeletes, TwoFactorAuthenticatable;

    /** Memo for {@see paysLatamPrice()}, which may reach Stripe. */
    private ?bool $paysLatamPriceMemo = null;

    /**
     * The attributes that are mass assignable.
     *
     * @var list<string>
     */
    protected $fillable = [
        'name',
        'email',
        'password',
        'onboarded_at',
        'onboarding_answers',
        'paywall_seen_at',
        'currency_code',
        'locale',
        'format_locale',
        'timezone',
        'current_space_id',
        'signup_plan',
    ];

    /**
     * The attributes that should be hidden for serialization.
     *
     * @var list<string>
     */
    protected $hidden = [
        'password',
        'two_factor_secret',
        'two_factor_recovery_codes',
        'remember_token',
        'stripe_id',
        'pm_type',
        'pm_last_four',
        'trial_ends_at',
        'price_arm',
        'signup_plan',
    ];

    /**
     * Get the attributes that should be cast.
     *
     * @return array<string, string>
     */
    protected function casts(): array
    {
        return [
            'email_verified_at' => 'datetime',
            'password' => 'hashed',
            // Cashier reads this as a date in onGenericTrial(). Nothing sets it
            // today, so the cast is what keeps that branch from fatalling the
            // day something does.
            'trial_ends_at' => 'datetime',
            'two_factor_confirmed_at' => 'datetime',
            'onboarded_at' => 'datetime',
            'onboarding_answers' => 'array',
            'paywall_seen_at' => 'datetime',
            'second_offer_shown_at' => 'datetime',
            'retention_coupon_redeemed_at' => 'datetime',
            'trial_extended_at' => 'datetime',
            'last_logged_in_at' => 'datetime',
            'last_active_at' => 'datetime',
            'transactions_last_visited_at' => 'datetime',
            'ai_consent_prompt_dismissed_at' => 'datetime',
            'uncategorized_prompt_snoozed_until' => 'datetime',
            'dashboard_setup_dismissed_at' => 'datetime',
            'ai_connector_notice_dismissed_at' => 'datetime',
        ];
    }

    /**
     * Memoized active space for the current request lifecycle.
     */
    protected ?Space $resolvedActiveSpace = null;

    protected static function booted(): void
    {
        static::created(function (User $user): void {
            $user->provisionPersonalSpace();
        });
    }

    public function isOnboarded(): bool
    {
        return $this->onboarded_at !== null;
    }

    public function hasSeenPaywall(): bool
    {
        return $this->paywall_seen_at !== null;
    }

    /**
     * Whether this user is offered Standard once more, now that their first
     * transactions are in: the paywall reached them before they had imported
     * anything, when the app had nothing of theirs to show, and they stayed on
     * the free plan. Only someone who never paid, and only once.
     *
     * Read on every Inertia request, so the cheap checks run first and only a
     * user still in the running pays for the single transactions query: there
     * must be transactions now, and the earliest must postdate the paywall.
     * A user who already had transactions at the paywall is ruled out for
     * good, and remembered as such so the query is not repeated.
     */
    public function isEligibleForSecondOffer(): bool
    {
        if (! $this->mayStillGetSecondOffer()) {
            return false;
        }

        $ruledOutKey = "second-offer:ruled-out:{$this->id}";

        if (Cache::has($ruledOutKey)) {
            return false;
        }

        /** @var Carbon|null $firstTransactionAt */
        $firstTransactionAt = $this->transactions()->withoutEstimates()->oldest()->value('created_at');

        if ($firstTransactionAt === null) {
            return false;
        }

        if ($firstTransactionAt->lessThanOrEqualTo($this->paywall_seen_at)) {
            // Already had data at the paywall: that never changes, so the
            // query is not worth paying again on every request.
            Cache::put($ruledOutKey, true, now()->addDays(30));

            return false;
        }

        return true;
    }

    /**
     * The part of {@see isEligibleForSecondOffer()} that needs no query of its
     * own: the flags, the offer not shown yet, the paywall seen, and a user
     * who has never paid and can be sent to Stripe.
     */
    private function mayStillGetSecondOffer(): bool
    {
        if (! self::asksToPayOnlyWithData()) {
            return false;
        }

        if ($this->second_offer_shown_at !== null || $this->paywall_seen_at === null) {
            return false;
        }

        return ! $this->hasProPlan()
            && ! $this->hasCanceledSubscription()
            && ! $this->cannotUseStripe();
    }

    /**
     * Whether Standard is only asked for once the user has data of their own: the
     * paywall and the onboarding AI gate wait for the first transactions, and
     * a free user who met the paywall empty is offered Standard once more after
     * importing. Both halves of `subscriptions.second_offer`, which only means
     * anything while subscriptions are sold at all.
     */
    public static function asksToPayOnlyWithData(): bool
    {
        return config('subscriptions.second_offer') && config('subscriptions.enabled');
    }

    /**
     * Whether the paywall should hold off for now: the user has no
     * transactions, so no bank connected and nothing for the AI to sort —
     * nothing the paid plan would do for them yet. Onboarding estimates do not
     * count: they are already sorted, one row per category.
     */
    public function hasNothingToPayForYet(): bool
    {
        return self::asksToPayOnlyWithData() && ! $this->transactions()->withoutEstimates()->exists();
    }

    /**
     * Record that the second offer was put in front of the user, so it is
     * never shown again (idempotent).
     */
    public function markSecondOfferShown(): void
    {
        if ($this->second_offer_shown_at === null) {
            $this->forceFill(['second_offer_shown_at' => now()])->save();
        }
    }

    /**
     * Whether this reader is holding anything the paid plan gates, and so has
     * something to hand back before the free plan is theirs.
     *
     * A bank connection always counts. An AI consent only counts alongside a
     * subscription, because the consent is recorded when the checkout *starts*
     * — somebody who read the gate, pressed the button and then closed Stripe
     * has consented to nothing that ever ran: `AiCategorizationGate` checks the
     * plan before every pass, so no data was sent. Counting that consent left
     * them on a paywall with no free plan on it and no escape hatch either for
     * the first few hours after onboarding.
     */
    public function hasPaidFeaturesToGiveUp(): bool
    {
        return $this->bankingConnections()->exists()
            || ($this->hasActiveAiConsent() && $this->subscriptions()->exists());
    }

    /**
     * Whether the paywall may offer the way down to the free plan, which
     * disconnects the user's banks and revokes their AI consent.
     *
     * Held back for the first few hours after onboarding (see
     * `subscriptions.free_plan_escape_delay_hours`), so a user who has just
     * finished connecting a bank gets to choose a plan before being invited to
     * throw that away. Without an `onboarded_at` there is no window to be past
     * — a half-onboarded user reaching the paywall is not offered the door.
     * Nor is a user inside a pause.
     */
    public function canEscapeToFreePlan(): bool
    {
        // Paused is not free: going down would disconnect the banks the
        // pause promised to keep.
        if ($this->onboarded_at === null || $this->hasPausedSubscription()) {
            return false;
        }

        return $this->onboarded_at
            ->addHours(config('subscriptions.free_plan_escape_delay_hours'))
            ->isPast();
    }

    /**
     * Which kind of paywall user this is, as recorded with a free-plan survey
     * answer.
     *
     * Anyone who paid and stopped is a former subscriber, whatever they still
     * hold: the paywall only shows them the former-subscriber screen while a
     * bank is connected, so someone who removed their banks by hand and kept
     * only the AI reaches the free-plan screen as `Hard`, and the screen alone
     * would record them as a user who never paid.
     */
    public function paywallGate(): PaywallGate
    {
        if ($this->hasCanceledSubscription()) {
            return PaywallGate::FormerSubscriber;
        }

        return $this->hasPaidFeaturesToGiveUp() ? PaywallGate::Hard : PaywallGate::Soft;
    }

    /** @return HasOne<UserSetting, $this> */
    public function setting(): HasOne
    {
        return $this->hasOne(UserSetting::class);
    }

    /** @return HasMany<Transaction, $this> */
    public function transactions(): HasMany
    {
        return $this->hasMany(Transaction::class);
    }

    /** @return HasMany<Account, $this> */
    public function accounts(): HasMany
    {
        return $this->hasMany(Account::class);
    }

    /** @return HasMany<Category, $this> */
    public function categories(): HasMany
    {
        return $this->hasMany(Category::class);
    }

    /** @return HasMany<Bank, $this> */
    public function banks(): HasMany
    {
        return $this->hasMany(Bank::class)
            ->where(function (Builder $query) {
                $query->whereNull('user_id')
                    ->orWhere('banks.user_id', $this->id);
            });
    }

    /** @return BelongsTo<Space, $this> */
    public function currentSpace(): BelongsTo
    {
        return $this->belongsTo(Space::class, 'current_space_id');
    }

    /** @return HasMany<Space, $this> */
    public function ownedSpaces(): HasMany
    {
        return $this->hasMany(Space::class, 'owner_id');
    }

    /**
     * The one personal space every user owns (created on registration).
     *
     * @return HasOne<Space, $this>
     */
    public function personalSpace(): HasOne
    {
        return $this->hasOne(Space::class, 'owner_id')->where('personal', true);
    }

    /**
     * Spaces the user was invited into (excludes the ones they own).
     *
     * @return BelongsToMany<Space, $this>
     */
    public function memberSpaces(): BelongsToMany
    {
        return $this->belongsToMany(Space::class, 'space_user')
            ->withPivot('role')
            ->withTimestamps();
    }

    /**
     * Every space the user can access: the ones they own plus the ones they were
     * invited into, ordered with the personal space first.
     *
     * @return Collection<int, Space>
     */
    public function accessibleSpaces(): Collection
    {
        return Space::query()
            ->where('owner_id', $this->id)
            ->orWhereHas('members', fn (Builder $query) => $query->whereKey($this->id))
            ->orderByDesc('personal')
            ->orderBy('name')
            ->get();
    }

    /**
     * Idempotently ensure the user has a personal space and points at it.
     */
    public function provisionPersonalSpace(): Space
    {
        $space = $this->ownedSpaces()->firstOrCreate(
            ['personal' => true],
            ['name' => 'Personal'],
        );

        if ($this->current_space_id === null) {
            $this->forceFill(['current_space_id' => $space->id])->saveQuietly();
        }

        return $space;
    }

    /**
     * The space the user is currently working in. Falls back to (and repairs
     * towards) the personal space when the pointer is missing or points at a
     * space the user can no longer access — e.g. after a membership is revoked or
     * a Business subscription lapses.
     */
    public function activeSpace(): Space
    {
        if ($this->resolvedActiveSpace !== null) {
            return $this->resolvedActiveSpace;
        }

        $space = $this->current_space_id !== null
            ? Space::query()->find($this->current_space_id)
            : null;

        if ($space === null || ! $space->hasMember($this)) {
            $space = $this->provisionPersonalSpace();
            $this->forceFill(['current_space_id' => $space->id])->saveQuietly();
        }

        return $this->resolvedActiveSpace = $space;
    }

    /** @return HasMany<AutomationRule, $this> */
    public function automationRules(): HasMany
    {
        return $this->hasMany(AutomationRule::class);
    }

    /** @return HasMany<AiConsent, $this> */
    public function aiConsents(): HasMany
    {
        return $this->hasMany(AiConsent::class);
    }

    /** @return HasMany<SuggestionRun, $this> */
    public function suggestionRuns(): HasMany
    {
        return $this->hasMany(SuggestionRun::class);
    }

    /** @return HasMany<IntegrationRequest, $this> */
    public function integrationRequests(): HasMany
    {
        return $this->hasMany(IntegrationRequest::class);
    }

    /** @return HasMany<IntegrationRequestVote, $this> */
    public function integrationRequestVotes(): HasMany
    {
        return $this->hasMany(IntegrationRequestVote::class);
    }

    /**
     * Whether the user has an active, current-version AI consent.
     */
    public function hasActiveAiConsent(string $scope = AiConsent::SCOPE_FINANCE): bool
    {
        return $this->aiConsents()->active($scope)->exists();
    }

    /**
     * Record an AI consent for the current consent version (idempotent).
     */
    public function recordAiConsent(string $scope = AiConsent::SCOPE_FINANCE): AiConsent
    {
        return $this->aiConsents()->firstOrCreate(
            [
                'scope' => $scope,
                'version' => (string) config('ai_suggestions.consent_version'),
                'revoked_at' => null,
            ],
            ['accepted_at' => now()],
        );
    }

    /**
     * Revoke any active AI consents for the given scope.
     */
    public function revokeAiConsent(string $scope = AiConsent::SCOPE_FINANCE): void
    {
        $this->aiConsents()->active($scope)->update(['revoked_at' => now()]);
    }

    /**
     * Whether the user has already answered the AI consent prompt (accepted or
     * dismissed it), so the transactions banner should no longer be shown.
     */
    public function hasDismissedAiConsentPrompt(): bool
    {
        return $this->ai_consent_prompt_dismissed_at !== null;
    }

    /**
     * Permanently dismiss the AI consent prompt (idempotent).
     */
    public function dismissAiConsentPrompt(): void
    {
        if ($this->ai_consent_prompt_dismissed_at === null) {
            $this->forceFill(['ai_consent_prompt_dismissed_at' => now()])->save();
        }
    }

    /** @return HasMany<Label, $this> */
    public function labels(): HasMany
    {
        return $this->hasMany(Label::class);
    }

    /** @return HasMany<UserMailLog, $this> */
    public function mailLogs(): HasMany
    {
        return $this->hasMany(UserMailLog::class);
    }

    /** @return HasMany<Budget, $this> */
    public function budgets(): HasMany
    {
        return $this->hasMany(Budget::class);
    }

    /** @return HasMany<SavingsGoal, $this> */
    public function savingsGoals(): HasMany
    {
        return $this->hasMany(SavingsGoal::class);
    }

    /** @return HasMany<Dashboard, $this> */
    public function dashboards(): HasMany
    {
        return $this->hasMany(Dashboard::class);
    }

    /** @return HasMany<WidgetDefinition, $this> */
    public function widgetDefinitions(): HasMany
    {
        return $this->hasMany(WidgetDefinition::class);
    }

    /**
     * The dashboard the app opens on. Null is the system dashboard.
     *
     * @return BelongsTo<Dashboard, $this>
     */
    public function defaultDashboard(): BelongsTo
    {
        return $this->belongsTo(Dashboard::class, 'default_dashboard_id');
    }

    /** @return HasMany<Achievement, $this> */
    public function achievements(): HasMany
    {
        return $this->hasMany(Achievement::class);
    }

    /** @return HasMany<FreePlanSurveyResponse, $this> */
    public function freePlanSurveyResponses(): HasMany
    {
        return $this->hasMany(FreePlanSurveyResponse::class);
    }

    /** @return HasMany<CancellationSurveyResponse, $this> */
    public function cancellationSurveyResponses(): HasMany
    {
        return $this->hasMany(CancellationSurveyResponse::class);
    }

    /** @return HasMany<MonthlySummary, $this> */
    public function monthlySummaries(): HasMany
    {
        return $this->hasMany(MonthlySummary::class);
    }

    /** @return HasMany<BankingConnection, $this> */
    public function bankingConnections(): HasMany
    {
        return $this->hasMany(BankingConnection::class);
    }

    /** @return HasMany<Import, $this> */
    public function imports(): HasMany
    {
        return $this->hasMany(Import::class);
    }

    /**
     * How long after onboarding the full import from another app stays open.
     * It is meant for moving in, not for the day-to-day: past this, a user
     * brings data in through the per-account import instead.
     */
    public const FULL_IMPORT_WINDOW_DAYS = 15;

    /**
     * Whether the user may start a full import from another app: while still
     * onboarding or for the first days after it, and only with the master
     * switch (`full_import.enabled`) on. Never on an account whose credentials
     * are public. The one place both the shared prop and the endpoints read it
     * from.
     */
    public function canUseFullImport(): bool
    {
        return ! $this->isRestrictedSharedAccount() && $this->isInFullImportWindow();
    }

    /**
     * How far back the header looks to decide whether the user adds
     * transactions by hand, and the share of them that has to be manual.
     */
    public const MANUAL_ENTRY_WINDOW_DAYS = 30;

    public const MANUAL_ENTRY_MIN_SHARE = 0.25;

    /**
     * Whether the user adds a meaningful share of their transactions by hand:
     * of the rows created inside the window, at least the minimum share were
     * typed in rather than imported or synced. Judged on `created_at`, not the
     * transaction date, so a big import months ago does not drown out what
     * the user does today.
     *
     * One aggregate, no rows loaded. Listing every source keeps the
     * (user_id, source, created_at) index seekable on the date range: without
     * it `source` sits unconstrained between the two and MySQL walks all of
     * the user's index entries instead of the last month's.
     */
    public function addsTransactionsByHand(): bool
    {
        $counts = $this->transactions()
            ->whereIn('source', TransactionSource::cases())
            ->where('created_at', '>=', now()->subDays(self::MANUAL_ENTRY_WINDOW_DAYS))
            ->toBase()
            ->selectRaw('COUNT(*) as total')
            ->selectRaw('SUM(CASE WHEN source = ? THEN 1 ELSE 0 END) as manual_count', [TransactionSource::ManuallyCreated->value])
            ->first();

        $total = (int) $counts->total;

        return $total > 0 && (int) $counts->manual_count / $total >= self::MANUAL_ENTRY_MIN_SHARE;
    }

    /**
     * Whether the onboarding window keeps the import open: the switch is on,
     * and the user is still onboarding or onboarded recently.
     */
    private function isInFullImportWindow(): bool
    {
        if (! config('full_import.enabled')) {
            return false;
        }

        return $this->onboarded_at === null || $this->onboarded_at->gt(now()->subDays(self::FULL_IMPORT_WINDOW_DAYS));
    }

    /**
     * The day the onboarding window closes, or null when there is no date to
     * show: before onboarding ends, once the window has closed, or with the
     * master switch off.
     */
    public function fullImportWindowEndsAt(): ?Carbon
    {
        if (! config('full_import.enabled')) {
            return null;
        }

        $endsAt = $this->onboarded_at?->copy()->addDays(self::FULL_IMPORT_WINDOW_DAYS);

        return $endsAt !== null && $endsAt->isFuture() ? $endsAt : null;
    }

    /**
     * Whether Settings shows the import page at all. It outlives the window
     * while an import can still be undone, so closing the window never strands
     * the only button that takes an import back out.
     */
    public function canSeeFullImportSettings(): bool
    {
        if ($this->isRestrictedSharedAccount()) {
            return false;
        }

        return $this->canUseFullImport() || $this->imports()->inUserData()->exists();
    }

    public function hasReceivedEmail(DripEmailType $type): bool
    {
        return $this->mailLogs()->where('email_type', $type)->exists();
    }

    /**
     * Whether the plan is on right now. Every Standard check goes through here
     * (the `subscribed` middleware, `canUseFeature()`, the shared props), so
     * a paused subscription, which Stripe and Cashier keep `active`, is taken
     * out here and nowhere else.
     */
    public function hasProPlan(): bool
    {
        if (! config('subscriptions.enabled')) {
            return true;
        }

        return $this->subscribed('default') && ! $this->hasPausedSubscription();
    }

    /**
     * The `default` subscription while it is inside its paused window: no
     * plan, no charge, everything the user put in kept. Null otherwise,
     * including a pause still to come, which leaves the plan on until the
     * paid period ends.
     */
    public function pausedSubscription(): ?PausableSubscription
    {
        if (! config('subscriptions.enabled')) {
            return null;
        }

        $subscription = $this->subscription('default');

        return $subscription instanceof PausableSubscription && $subscription->valid() && $subscription->isPaused()
            ? $subscription
            : null;
    }

    /**
     * Whether the user paused their plan and is inside the pause. They are not
     * on the free plan: their banks stay connected (only the syncing stops)
     * and they are never offered the way down to it.
     */
    public function hasPausedSubscription(): bool
    {
        return $this->pausedSubscription() !== null;
    }

    /**
     * Whether the user is on the free plan: no plan, and no pause either. The
     * mail and the clean-up meant for free users (the offers, the month-end
     * closing of their banks) go by this, never by `! hasProPlan()`, which a
     * paused subscriber also answers.
     */
    public function isOnFreePlan(): bool
    {
        return ! $this->hasProPlan() && ! $this->hasPausedSubscription();
    }

    /**
     * Demo, press and end-to-end fixture accounts are seeded with a made-up
     * Stripe subscription, so every path that would hand that id back to Stripe
     * has to bail out first or the call 404s.
     */
    public function hasSeededSubscription(): bool
    {
        $stripeId = (string) $this->subscription('default')?->stripe_id;

        return Str::startsWith($stripeId, ['sub_demo_', 'sub_press_', 'sub_e2e_']);
    }

    /**
     * Whether the account must never be handed to Stripe. A seeded subscription
     * carries a made-up `stripe_id`, and the shared accounts are checked by
     * e-mail as well so the gap before their first seed is covered too — without
     * it, a billing-portal visit would create a real Stripe customer for an
     * account whose credentials are public.
     */
    public function cannotUseStripe(): bool
    {
        return $this->hasSeededSubscription() || $this->isDemoAccount() || $this->isPressAccount();
    }

    /**
     * The price tier this user is quoted and may check out at: the regional
     * `latam` one while it is offered and they were placed in it at signup,
     * the default one otherwise. Only what they are *offered* — what a
     * subscriber can use follows the price they pay (`SubscribedPlan::tierFor`).
     */
    public function offeredPriceTier(): string
    {
        if (config('subscriptions.latam_pricing') && $this->price_arm === PriceTiers::LATAM) {
            return PriceTiers::LATAM;
        }

        return PriceTiers::DEFAULT;
    }

    /**
     * The configured plans quoted at the tier this user is offered.
     *
     * @return array<string, array<string, mixed>>
     */
    public function offeredPlans(): array
    {
        return PriceTiers::configuredPlansFor($this->offeredPriceTier());
    }

    /**
     * Whether the user can access the given feature on their current plan.
     */
    public function canUseFeature(PlanFeature $feature): bool
    {
        if (! $feature->requiresProPlan()) {
            return true;
        }

        if (! $this->hasProPlan()) {
            return false;
        }

        return $feature !== PlanFeature::BankAggregator || ! $this->paysLatamPrice();
    }

    /**
     * Whether the default subscription pays the regional latam price, the
     * plan that leaves the bank aggregator out. Read off the price actually
     * paid, never the tier offered, and regardless of whether that tier is
     * still offered: turning the latam flag off does not hand banks to the
     * people already paying it.
     *
     * A tier Stripe cannot tell us (an outage, an unknown price, a seeded
     * subscription) counts as not latam, so a lookup that fails never takes
     * banks away from a standard payer.
     */
    public function paysLatamPrice(): bool
    {
        if (! config('subscriptions.enabled') || ! $this->subscribed('default')) {
            return false;
        }

        // Asked on every Inertia request and by every gate on the way, so it is
        // worked out once per instance.
        return $this->paysLatamPriceMemo ??= app(SubscribedPlan::class)->isLatam($this, $this->subscription('default'));
    }

    public function hasPastDueSubscription(): bool
    {
        if (! config('subscriptions.enabled')) {
            return false;
        }

        $subscription = $this->subscription('default');

        return $subscription !== null
            && $subscription->stripe_status === 'past_due'
            && ! $subscription->ended();
    }

    /**
     * The failed invoice of the unpaid subscription that is waiting on the
     * bank's confirmation (3D Secure), read from the rows the Stripe webhooks
     * keep, so the payment banner can offer to confirm it without asking
     * Stripe on every request.
     */
    public function paymentAwaitingConfirmation(): ?FailedInvoice
    {
        $subscription = $this->unpaidSubscription();

        if ($subscription === null) {
            return null;
        }

        return FailedInvoice::query()
            ->open()
            ->awaitingConfirmation()
            ->where('stripe_subscription_id', $subscription->stripe_id)
            ->latest('action_required_at')
            ->first();
    }

    public function hasCanceledSubscription(): bool
    {
        if (! config('subscriptions.enabled')) {
            return false;
        }

        $subscription = $this->subscription('default');

        return $subscription !== null
            && $subscription->stripe_status === 'canceled'
            && $subscription->ended();
    }

    /**
     * Stripe statuses that leave an invoice Stripe can still put on the card.
     *
     * Deliberately an allowlist: a status we do not know about must not block account
     * deletion, or an unfamiliar one traps the user with nothing to cancel. Cashier's
     * `valid()` cannot stand in for this — it reports `unpaid` and `incomplete` as
     * inactive while Stripe keeps their invoices open. (`past_due` is absent from that
     * list only because {@see Cashier::keepPastDueSubscriptionsActive()}
     * is enabled in AppServiceProvider, so don't reach for `valid()` here again.)
     */
    private const COLLECTABLE_STRIPE_STATUSES = [
        StripeSubscription::STATUS_ACTIVE,
        StripeSubscription::STATUS_TRIALING,
        StripeSubscription::STATUS_PAST_DUE,
        StripeSubscription::STATUS_UNPAID,
        StripeSubscription::STATUS_INCOMPLETE,
    ];

    /**
     * The collectable statuses whose latest invoice was never paid.
     */
    private const UNPAID_STRIPE_STATUSES = [
        StripeSubscription::STATUS_PAST_DUE,
        StripeSubscription::STATUS_UNPAID,
        StripeSubscription::STATUS_INCOMPLETE,
    ];

    /**
     * The subscription Stripe can still collect on, whatever its payment state.
     * A cancelled one (`ends_at` set, in grace period or over) issues no further
     * invoices, so it does not count and does not stand in the way of deletion.
     */
    public function collectableSubscription(): ?Subscription
    {
        $subscription = $this->subscription('default');

        if ($subscription === null || $subscription->canceled()) {
            return null;
        }

        return in_array($subscription->stripe_status, self::COLLECTABLE_STRIPE_STATUSES, true)
            ? $subscription
            : null;
    }

    /**
     * Whether the user is still being billed: on a trial or holding a subscription
     * Stripe can still collect on.
     */
    public function hasActiveSubscriptionOrTrial(): bool
    {
        if (! config('subscriptions.enabled')) {
            return false;
        }

        if ($this->onGenericTrial()) {
            return true;
        }

        return $this->collectableSubscription() !== null;
    }

    /**
     * The collectable subscription whose last charge failed: a trial that ended
     * on a card that was declined, or a renewal Stripe is still retrying.
     *
     * Nothing was paid for the period it is chasing, so there is nothing to
     * settle before leaving: the billing page cancels it on the spot, and so does
     * deleting the account. Making the user cancel it in Stripe's portal first
     * trapped them: `unpaid` and `incomplete` are not `subscribed()`, so the
     * billing page never offered the portal, and the paywall had no way out.
     */
    public function unpaidSubscription(): ?Subscription
    {
        if (! config('subscriptions.enabled')) {
            return null;
        }

        $subscription = $this->collectableSubscription();

        return in_array($subscription?->stripe_status, self::UNPAID_STRIPE_STATUSES, true)
            ? $subscription
            : null;
    }

    /**
     * Whether account deletion has to wait until the user cancels their plan
     * themselves: a trial, or a subscription that is paid up. An unpaid one is
     * cancelled by the deletion instead (see {@see unpaidSubscription()}).
     */
    public function mustCancelSubscriptionBeforeDeleting(): bool
    {
        return $this->unpaidSubscription() === null && $this->hasActiveSubscriptionOrTrial();
    }

    /**
     * The tax rates that should apply to the customer's subscriptions.
     *
     * @return array<int, string>
     */
    public function taxRates(): array
    {
        return config('subscriptions.tax_rates', []);
    }

    public function isDemoAccount(): bool
    {
        return $this->email === config('app.demo.email');
    }

    /**
     * The press account: a second shared login, handed to journalists so they
     * can drive the AI Connector on seeded Spanish data. Unlike the demo it is
     * allowed to use the MCP, which is the whole point of it.
     */
    public function isPressAccount(): bool
    {
        return $this->email === config('app.press.email');
    }

    /**
     * Whether the demo account's restrictions apply. Local is exempt so the
     * account stays usable in development, matching BlockSharedAccountActions.
     */
    public function isRestrictedDemoAccount(): bool
    {
        return $this->isDemoAccount() && ! app()->environment('local');
    }

    /**
     * Whether the user is one of the accounts whose credentials are public and
     * whose data everyone holding them shares. Nothing destructive and nothing
     * that could hijack the login is allowed on those, and no real bank may be
     * connected to one. Local is exempt so both stay usable in development.
     */
    public function isRestrictedSharedAccount(): bool
    {
        return ($this->isDemoAccount() || $this->isPressAccount()) && ! app()->environment('local');
    }

    /**
     * The e-mail addresses of the shared accounts, whatever the environment.
     * Their traffic is demo traffic, so metrics and automated emails leave them
     * out (see `excludingSharedAccounts`).
     *
     * @return list<string>
     */
    public static function sharedAccountEmails(): array
    {
        return array_values(array_filter([
            (string) config('app.demo.email'),
            (string) config('app.press.email'),
        ]));
    }

    /**
     * @param  Builder<User>  $query
     * @return Builder<User>
     */
    public function scopeExcludingSharedAccounts(Builder $query): Builder
    {
        return $query->whereNotIn($query->qualifyColumn('email'), self::sharedAccountEmails());
    }

    /**
     * The ADMIN_EMAIL accounts, a comma-separated list: the only ones that can
     * open /admin, and the only ones whose integration requests are approved
     * on the spot. Matched case-insensitively. Fails closed, so with
     * ADMIN_EMAIL unset nobody is an admin - not even a user whose own email
     * is empty.
     */
    public function isAdmin(): bool
    {
        return filled($this->email)
            && in_array(mb_strtolower($this->email), self::adminEmails(), true);
    }

    /**
     * The addresses in ADMIN_EMAIL, trimmed and lowercased, blanks dropped.
     *
     * @return list<string>
     */
    public static function adminEmails(): array
    {
        return collect(explode(',', (string) config('app.admin_email')))
            ->map(fn (string $email): string => mb_strtolower(trim($email)))
            ->filter()
            ->values()
            ->all();
    }

    public function preferredLocale(): string
    {
        return $this->locale ?? 'en';
    }

    /**
     * The locale this reader's amounts and dates are written in — a full region
     * like `es-MX`, not the two letters {@see preferredLocale()} returns.
     *
     * Null until a request detects it from the browser, so until then it reads
     * as whatever the language formatted like before the column existed.
     */
    public function formatLocale(): string
    {
        return $this->format_locale ?? app(FormatLocaleOptions::class)->fallbackFor($this->locale);
    }

    /**
     * The stored timezone when it is a real identifier, or null when there is
     * none (about 180 users never sent one) or it does not parse.
     *
     * Use it where "unknown" must behave differently from the fallback, such as
     * quiet hours. Everywhere else read {@see localTimezone()}.
     */
    public function validTimezone(): ?string
    {
        if ($this->timezone === null) {
            return null;
        }

        try {
            new DateTimeZone($this->timezone);

            return $this->timezone;
        } catch (Exception) {
            return null;
        }
    }

    /**
     * The timezone this user's calendar runs in: their own, or the app's when it
     * is unknown or invalid.
     */
    public function localTimezone(): string
    {
        return $this->validTimezone() ?? (string) config('app.timezone');
    }

    /**
     * A day as this user's calendar has it, written out in the app's locale
     * ("December 9, 2026"), for a sentence that names it.
     */
    public function localDate(CarbonInterface $date): string
    {
        return $date->toImmutable()
            ->setTimezone($this->localTimezone())
            ->locale(app()->getLocale())
            ->isoFormat('LL');
    }

    /**
     * The current instant on this user's wall clock, in {@see localTimezone()}.
     */
    public function localNow(): Carbon
    {
        return now($this->localTimezone());
    }

    /**
     * The date it is for this user right now, as midnight in the *app*
     * timezone.
     *
     * The server clock is UTC, so `today()` is tomorrow for an American user
     * every evening and yesterday for an Asian one every morning. Anything that
     * decides which day, week or month is "current" for a user (the period in
     * progress, what has ended) must read this instead. Only the date is the
     * user's: it is re-anchored in the app timezone so it compares and stores
     * like the plain `date` columns and every other `today()` it meets. Never
     * change the app timezone per request instead: that would skew every stored
     * timestamp.
     */
    public function localToday(): Carbon
    {
        return Carbon::parse($this->localNow()->toDateString());
    }

    public function isDeleted(): bool
    {
        return $this->trashed();
    }

    /**
     * Soft-deletes the user, so their foreign keys never cascade. The widgets
     * their agent wrote (code, not financial records) and the dashboards that
     * hold them go with the account right away.
     */
    public function markAsDeleted(): void
    {
        if ($this->trashed()) {
            return;
        }

        DB::transaction(function () {
            $this->forceFill([
                'email' => $this->deletedEmail(),
            ])->saveQuietly();

            $this->widgetDefinitions()->delete();
            $this->dashboards()->delete();

            $this->delete();
        });
    }

    /**
     * Suppression is what the mailbox told us — it hard-bounced or reported us
     * as spam — and it outranks anything the user chose, unlike the `notify_*`
     * settings. Callers that skip on this write no mail log, so the email is
     * still pending if the address is ever fixed.
     */
    public function canReceiveEmails(): bool
    {
        return ! $this->isDeleted()
            && ! SuppressedEmailAddress::isSuppressed((string) $this->email);
    }

    public function wantsBankTransactionsSyncedEmail(): bool
    {
        return $this->setting->notify_on_bank_transactions_synced ?? true;
    }

    public function wantsInactiveNoBankEmail(): bool
    {
        return $this->setting->notify_on_inactive_no_bank ?? true;
    }

    /**
     * The monthly report and the reminder that precedes it share one switch:
     * nobody wants the nudge without the report. Opt-out, because it is a report
     * about the user's own data rather than a campaign.
     */
    public function wantsMonthlySummaryEmail(): bool
    {
        return $this->setting->notify_monthly_summary ?? true;
    }

    /**
     * Where a new monthly savings goal's month-end reminder starts. On unless
     * the user turned the default off.
     */
    public function wantsSavingsGoalRemindersByDefault(): bool
    {
        return $this->setting->savings_goal_notify_on_month_end_reminder ?? true;
    }

    /**
     * The email about a new forecast alert. The bell rings either way.
     */
    public function wantsForecastAlertEmail(): bool
    {
        return $this->setting->forecast_notify_email ?? true;
    }

    /**
     * The one email a day the medals can produce. The rows in the bell are the
     * record of what happened and stay whatever this says.
     */
    public function wantsAchievementsEmail(): bool
    {
        return $this->setting->notify_achievements ?? true;
    }

    /**
     * Product news and offers: the onboarding sequence, the feature nudges, the
     * promos and the broadcast updates. See {@see DripEmailType::marketing()}
     * for exactly which emails it covers.
     *
     * Opt-out, and it can only ever silence that list: account, bank and billing
     * mail ignore it, as do the monthly summary and the achievements email,
     * which have switches of their own.
     */
    public function wantsMarketingEmails(): bool
    {
        return $this->setting->notify_marketing ?? true;
    }

    /**
     * Whether a nudge email reached this user recently enough that another one
     * would read as pestering. `$except` leaves one type out, so an email never
     * silences itself — its own cadence is governed by its own dedupe key.
     *
     * The manual-only user is the audience of almost every nudge we have, so
     * without this the monthly reminder and `inactive_no_bank` would land in the
     * same week saying the same thing. Operational mail (banks, billing,
     * verification) is not in {@see DripEmailType::nudges()} and ignores this.
     */
    public function hasReceivedNudgeSince(Carbon $since, ?DripEmailType $except = null): bool
    {
        $types = array_column(DripEmailType::nudges(), 'value');

        return $this->mailLogs()
            ->whereIn('email_type', array_diff($types, [$except?->value]))
            ->where('sent_at', '>=', $since)
            ->exists();
    }

    public function routeNotificationForMail(?Notification $notification = null): ?string
    {
        if (! $this->canReceiveEmails()) {
            return null;
        }

        $email = trim((string) $this->email);

        if ($email === '' || filter_var($email, FILTER_VALIDATE_EMAIL) === false) {
            Log::warning('Skipping mail notification: invalid recipient email', [
                'user_id' => $this->getKey(),
                'notification' => $notification ? $notification::class : null,
            ]);

            return null;
        }

        return $email;
    }

    public function sendEmailVerificationNotification(): void
    {
        if (! $this->canReceiveEmails()) {
            return;
        }

        $this->notify(new VerifyEmailNotification);
    }

    private function deletedEmail(): string
    {
        $timestamp = $this->freshTimestamp()->format('YmdHis');
        $originalEmail = $this->getOriginal('email');
        $candidate = "{$timestamp}_{$originalEmail}";

        if (! static::withTrashed()->where('email', $candidate)->exists()) {
            return $candidate;
        }

        return "{$timestamp}_{$this->getKey()}_{$originalEmail}";
    }
}
