<?php

namespace App\Http\Middleware;

use App\Enums\AccountType;
use App\Enums\BankingProvider;
use App\Features\BrokerImports;
use App\Features\Forecast;
use App\Features\RecurringChargesInTransactions;
use App\Http\Controllers\OnboardingImportLinkController;
use App\Models\BankingConnection;
use App\Models\Transaction;
use App\Models\User;
use App\Services\Achievements\Catalog;
use App\Services\Achievements\Challenges;
use App\Services\Ai\AiImportMappingGate;
use App\Services\CurrencyOptions;
use App\Services\FormatLocaleOptions;
use App\Services\Notifications\NotificationFeed;
use App\Services\Subscriptions\SecondOfferDiscount;
use App\Services\Subscriptions\TrialEndingBanner;
use App\Services\UserCollectionVersions;
use App\Support\PriceTiers;
use App\Support\PricingRegion;
use Closure;
use Illuminate\Http\Request;
use Inertia\Inertia;
use Inertia\Middleware;
use Inertia\OnceProp;
use Laravel\Pennant\Feature;

class HandleInertiaRequests extends Middleware
{
    /** The plan feature line (`subscriptions.plans.*.features`) the latam price does not include. */
    private const BANK_CONNECTION_FEATURE = 'Connect bank accounts';

    /** Enough for the banner to name every bank in practice, bounded on every response. */
    private const BANK_CONNECTION_ISSUES_LIMIT = 10;

    public function __construct(
        private CurrencyOptions $currencyOptions,
        private FormatLocaleOptions $formatLocales,
        private NotificationFeed $notifications,
        private Catalog $catalog,
        private Challenges $challenges,
        private AiImportMappingGate $aiImportMappingGate,
        private UserCollectionVersions $collectionVersions,
        private TrialEndingBanner $trialEndingBanner,
    ) {}

    /**
     * The root template that's loaded on the first page visit.
     *
     * @see https://inertiajs.com/server-side-setup#root-template
     *
     * @var string
     */
    protected $rootView = 'app';

    /**
     * Determines the current asset version.
     *
     * @see https://inertiajs.com/asset-versioning
     */
    public function version(Request $request): ?string
    {
        return parent::version($request);
    }

    /**
     * Define the props that are shared by default.
     *
     * @see https://inertiajs.com/shared-data
     *
     * @return array<string, mixed>
     */
    public function share(Request $request): array
    {
        $user = $request->user();
        $showsSecondOffer = $this->memoize(fn (): bool => $this->showsSecondOffer($request, $user));

        return [
            ...parent::share($request),
            'flash' => [
                'success' => $request->session()->get('success'),
                'error' => $request->session()->get('error'),
                'saved_automation_rule_id' => $request->session()->get('saved_automation_rule_id'),
                'saved_automation_rule_token' => $request->session()->get('saved_automation_rule_token'),
                'import_link_account_id' => $request->session()->get(OnboardingImportLinkController::FLASH_KEY),
            ],
            'name' => config('app.name'),
            'appUrl' => config('app.url'),
            'version' => config('app.version'),
            'auth' => [
                'user' => $user,
                'hasProPlan' => $user?->hasProPlan() ?? false,
                // Set inside a pause, so the upsells say the plan is paused
                // instead of selling it again. `resumesAt` is null only for a
                // pause with no end.
                'pausedSubscription' => $this->pausedSubscriptionFor($user),
                'bankAggregatorLocked' => $user?->paysLatamPrice() ?? false,
                'isDemoAccount' => $user?->isRestrictedDemoAccount() ?? false,
                'isSharedAccount' => $user?->isRestrictedSharedAccount() ?? false,
                'isAdmin' => $user?->isAdmin() ?? false,
            ],
            'subscriptionPaymentIssue' => $this->subscriptionPaymentIssueFor($user),
            'demoEnabled' => (bool) config('app.demo.enabled'),
            'openBankingEnabled' => (bool) config('services.enablebanking.enabled'),
            'demoCredentials' => $this->demoCredentials($request, $user),
            'subscriptionsEnabled' => config('subscriptions.enabled', false),
            'showSecondOffer' => $showsSecondOffer,
            'secondOfferBacklog' => fn (): ?array => $showsSecondOffer() ? $this->uncategorizedBacklog($user) : null,
            'trialEndingBanner' => fn (): ?array => $this->trialEndingBannerFor($request, $user),
            'aiCategorizationUpsellRate' => (int) config('ai_categorization.upsell_sample_rate'),
            'aiImportMappingEnabled' => $user !== null && $this->aiImportMappingGate->allows($user),
            'pricing' => [
                'plans' => config('subscriptions.plans', []),
                'defaultPlan' => config('subscriptions.default_plan', 'yearly'),
                'bestValuePlan' => config('subscriptions.best_value_plan', null),
                'promo' => config('subscriptions.promo', []),
                'currency' => strtoupper(config('cashier.currency', 'eur')),
                'secondOfferDiscount' => app(SecondOfferDiscount::class)->quote(),
                ...$this->latamPricing($user),
            ],
            'chartColorScheme' => $user?->setting?->chart_color_scheme->value ?? 'colorful',
            'includeLoansInNetWorthChart' => $user?->setting->include_loans_in_net_worth_chart ?? false,
            'includeRealEstateInNetWorthChart' => $user?->setting->include_real_estate_in_net_worth_chart ?? false,
            'sidebarOpen' => ! $request->hasCookie('sidebar_state') || $request->cookie('sidebar_state') === 'true',
            'features' => $this->resolveFeatureFlags(),
            'notifications' => fn (): ?array => $this->notificationsFor($user),
            'achievements' => fn (): ?array => $this->achievementsFor($request, $user),
            'challenges' => fn (): ?array => $this->challengesFor($request, $user),
            ...$this->userCollectionProps($user),
            // Resolved once and kept by the client for an hour, so the aggregate
            // runs on a full page load rather than on every visit. Keyed by the
            // user: the client keeps once props across a login, and the guest's
            // `false` from the login page would otherwise hide the button for
            // the hour that follows.
            'showHeaderAddTransaction' => Inertia::once(fn (): bool => $this->showsHeaderAddTransaction($user))
                ->as('showHeaderAddTransaction:'.($user->id ?? 'guest'))
                ->until(now()->addHour()),
            'locale' => $this->formatLocaleFor($request, $user),
            'translations' => fn (): OnceProp => $this->translationsProp(),
            'currencies' => [
                'profile' => $this->currencyOptions->primaryOptions(),
                'accounts' => $this->currencyOptions->accountOptions(),
                // Keyed by code rather than folded into the two lists above:
                // a transaction can be in a currency no longer offered, and it
                // still has to render at the right scale.
                'decimals' => $this->currencyOptions->decimalsMap(),
            ],
            // Codes only: the picker writes each one's country name and its
            // live example with `Intl`, the way `useConnectCountries()` already
            // does, so 43 country names never need a translation entry — and
            // the list never exists twice, once in PHP and once in TypeScript.
            'formatLocales' => $this->formatLocales->codes(),
        ];
    }

    /**
     * The regional latam price, while it is offered, and what decides who
     * sees it: a signed-in user's tier was fixed at signup, so it is handed
     * down as is; an anonymous visitor is placed by the browser's timezone,
     * checked against the backend's own list so the rule exists once. Off,
     * nothing is shared and every screen quotes the default price.
     *
     * The latam plans leave out the bank-connection feature line, because
     * that is the one thing the price does not include.
     *
     * @return array{latam?: array{plans: array<string, array<string, mixed>>, timezones: list<string>|null}, offeredTier?: string|null}
     */
    private function latamPricing(?User $user): array
    {
        if (! config('subscriptions.latam_pricing')) {
            return [];
        }

        $plans = array_map(
            fn (array $plan): array => [
                ...$plan,
                'features' => array_values(array_diff($plan['features'] ?? [], [self::BANK_CONNECTION_FEATURE])),
            ],
            PriceTiers::configuredPlansFor(PriceTiers::LATAM),
        );

        return [
            'latam' => [
                'plans' => $plans,
                'timezones' => $user === null ? PricingRegion::latamTimezones() : null,
            ],
            'offeredTier' => $user?->offeredPriceTier(),
        ];
    }

    /**
     * Whether the app shell puts the second offer in front of the user:
     * only once they are past onboarding and away from the paywall's own
     * pages, where the dialog would argue with the screen it sits on.
     */
    private function showsSecondOffer(Request $request, ?User $user): bool
    {
        return $user !== null
            && $user->isOnboarded()
            && ! $this->isSubscriptionFlow($request)
            && $user->isEligibleForSecondOffer();
    }

    /**
     * What the payment banner asks for: confirming a payment the bank holds
     * for 3D Secure, which no retry and no new card would fix, or else a new
     * payment method for a declined one.
     *
     * @return array{status: 'requires_action'|'past_due', action_url: string}|null
     */
    private function subscriptionPaymentIssueFor(?User $user): ?array
    {
        $awaitingConfirmation = $user?->paymentAwaitingConfirmation();

        if ($awaitingConfirmation !== null) {
            return ['status' => 'requires_action', 'action_url' => $awaitingConfirmation->confirmationUrl()];
        }

        return $user?->hasPastDueSubscription() ? [
            'status' => 'past_due',
            'action_url' => route('settings.billing.portal', ['flow' => 'payment_method_update']),
        ] : null;
    }

    /**
     * The trial-ending reminder, for the app shell only: never on the
     * subscription screens or to a reader still onboarding, whose pages draw
     * no shell to put it in.
     *
     * @return array<string, mixed>|null
     */
    private function trialEndingBannerFor(Request $request, ?User $user): ?array
    {
        if ($user === null || ! $user->isOnboarded() || $this->isSubscriptionFlow($request)) {
            return null;
        }

        return $this->trialEndingBanner->for($user);
    }

    /**
     * What the second offer argues with: how many of the user's movements still
     * have no category, and the three latest of them to show by name. Only
     * read while the offer is on screen, so nobody else pays for the queries.
     *
     * @return array{count: int, recent: list<array{id: string, description: string, amount: int, currency_code: string}>}
     */
    private function uncategorizedBacklog(User $user): array
    {
        $uncategorized = fn () => $user->transactions()->pendingAiCategorization();

        return [
            'count' => $uncategorized()->count(),
            'recent' => $uncategorized()
                ->orderByDesc('transaction_date')
                ->orderByDesc('created_at')
                ->limit(3)
                ->get(['id', 'description', 'amount', 'currency_code'])
                ->map(fn (Transaction $transaction): array => [
                    'id' => $transaction->id,
                    'description' => (string) $transaction->description,
                    'amount' => $transaction->amount,
                    'currency_code' => $transaction->currency_code,
                ])
                ->all(),
        ];
    }

    /**
     * A closure that runs `$resolve` the first time it is called and hands back
     * the same answer after that, for a lazy prop another one depends on.
     *
     * @template T
     *
     * @param  Closure(): T  $resolve
     * @return Closure(): T
     */
    private function memoize(Closure $resolve): Closure
    {
        $resolved = false;
        $value = null;

        return function () use ($resolve, &$resolved, &$value): mixed {
            if (! $resolved) {
                $value = $resolve();
                $resolved = true;
            }

            return $value;
        };
    }

    /**
     * Whether the header offers its own add-transaction button: only to the
     * onboarded readers who add a meaningful share of their transactions by
     * hand, and who still own an account to file one in. Everyone else reaches
     * the dialog from the transactions list. The account check runs last, so
     * only the readers who qualify pay for it.
     */
    private function showsHeaderAddTransaction(?User $user): bool
    {
        if ($user === null || ! $user->isOnboarded() || ! $user->addsTransactionsByHand()) {
            return false;
        }

        return $user->accounts()
            ->whereNull('archived_at')
            ->whereIn('type', AccountType::withTransactionLedger())
            ->exists();
    }

    /**
     * How far through the medals the reader is, for the account menu.
     *
     * Read off the user's own row rather than counted, because this is drawn on
     * every screen and the figure moves once a day: the nightly sweep keeps
     * `achievements_count` in step. Null for guests.
     *
     * @return array{unlocked: int, total: int}|null
     */
    private function achievementsFor(Request $request, ?User $user): ?array
    {
        if ($user === null || $this->isSubscriptionFlow($request)) {
            return null;
        }

        return [
            'unlocked' => (int) $user->achievements_count,
            'total' => $this->catalog->all()->count(),
        ];
    }

    /**
     * The two medals the chrome puts in front of the reader rather than waiting
     * to be looked up: the visit streak in the header, and what is left to
     * categorize this month. Null for guests and for readers still onboarding,
     * for the same reason the bell below is: the wizard is not the app's chrome,
     * and the toasts these feed render over whatever step the reader is on —
     * one of them landed on top of the reveal's own button.
     *
     * @return array<string, mixed>|null
     */
    private function challengesFor(Request $request, ?User $user): ?array
    {
        if ($user === null || ! $user->isOnboarded() || $this->isSubscriptionFlow($request)) {
            return null;
        }

        return $this->challenges->for($user);
    }

    /**
     * Whether this request is one of the subscription screens, which are no
     * more the app's chrome than the wizard is: the paywall is a single
     * decision on a page of its own, and a nudge to go and categorize things
     * lands on top of it arguing for somewhere else to be.
     */
    private function isSubscriptionFlow(Request $request): bool
    {
        return $request->routeIs('subscribe', 'subscribe.*');
    }

    /**
     * The bell's badge and its latest rows. Null for guests and for readers
     * still onboarding, so the frontend has one thing to check before drawing
     * it.
     *
     * @return array{unread: int, recent: list<array<string, mixed>>}|null
     */
    private function notificationsFor(?User $user): ?array
    {
        if ($user === null || ! $user->isOnboarded()) {
            return null;
        }

        return $this->notifications->forBell($user);
    }

    /**
     * The props that list the user's own records. Guests get empty lists so the
     * frontend can read them unconditionally.
     *
     * The banking connections stay plain closures: they are small, and which
     * of them have expired moves with the clock rather than with a write.
     *
     * @return array<string, Closure>
     */
    private function userCollectionProps(?User $user): array
    {
        if ($user === null) {
            return array_fill_keys([
                'bankConnectionIssues',
                'bankingConnections',
                'accounts',
                'categories',
                'banks',
                'automationRules',
                'labels',
            ], fn () => []);
        }

        return [
            'bankConnectionIssues' => fn (): array => $this->bankConnectionIssuesFor($user),
            'bankingConnections' => fn () => $user->bankingConnections()
                ->get(['id', 'aspsp_name', 'provider', 'status'])
                ->map(fn (BankingConnection $connection): array => [
                    'id' => $connection->id,
                    'aspsp_name' => $connection->aspsp_name,
                    'provider' => $connection->provider->value,
                    'status' => $connection->status->value,
                ])
                ->all(),
            ...$this->versionedCollectionProps($user, [
                'accounts' => fn () => $user->accounts()
                    ->with(['bank', 'realEstateDetail:id,account_id,linked_loan_account_id'])
                    ->orderBy('name')
                    ->get()
                    ->makeHidden('realEstateDetail'),
                'categories' => fn () => $user->categories()
                    ->forDisplay()
                    ->get(),
                'banks' => fn () => $user->banks()
                    ->orderBy('name')
                    ->get(),
                'automationRules' => fn () => $user->automationRules()
                    ->with(['category', 'labels'])
                    ->orderBy('priority')
                    ->get(),
                'labels' => fn () => $user->labels()
                    ->orderBy('name')
                    ->get(),
            ]),
        ];
    }

    /**
     * The connections that stopped syncing until the user reconnects them, for
     * the app-wide banner. An Enable Banking connection carries the URL that
     * restarts its consent at the bank; one through an API-key provider is fixed
     * by updating its credentials on the connections page, so it carries none.
     *
     * Connections through a provider the user's plan does not include are left
     * out (a lapsed subscription, or the bank aggregator on the latam price):
     * the plan neither syncs nor reconnects them, so the warning would only
     * lead to a paywall the user never asked about.
     *
     * @return list<array{id: string, aspsp_name: string, provider: string, reason: 'expired'|'error', reconnect_url: string|null}>
     */
    private function bankConnectionIssuesFor(User $user): array
    {
        return $user->bankingConnections()
            ->needingReconnect()
            ->whereNotIn('provider', array_values(array_filter(
                BankingProvider::cases(),
                fn (BankingProvider $provider): bool => ! $user->canUseFeature($provider->planFeature()),
            )))
            ->orderBy('aspsp_name')
            ->limit(self::BANK_CONNECTION_ISSUES_LIMIT)
            ->get(['id', 'aspsp_name', 'provider', 'status', 'valid_until'])
            ->map(fn (BankingConnection $connection): array => [
                'id' => $connection->id,
                'aspsp_name' => $connection->aspsp_name,
                'provider' => $connection->provider->value,
                'reason' => $connection->isExpired() ? 'expired' : 'error',
                'reconnect_url' => $connection->isEnableBanking()
                    ? route('open-banking.reconnect', $connection)
                    : null,
            ])
            ->all();
    }

    /**
     * Wrap each list as a once prop the client keeps between visits, keyed by
     * the user and a fingerprint of the rows behind it. Any write moves the
     * fingerprint, so the next response carries a key the client does not hold
     * and the list comes down again — after a redirect, a reload or a plain
     * navigation alike — while a visit that changed nothing skips the queries
     * and the payload. A partial reload that names the prop always resolves it.
     *
     * The key is worked out only when a response is built (one query for all
     * five), not on the JSON endpoints that run this middleware too. The hour
     * is a backstop for a write the fingerprint cannot see, such as a second
     * edit within the same second as the read before it.
     *
     * @param  array<string, Closure>  $collections
     * @return array<string, Closure>
     */
    private function versionedCollectionProps(User $user, array $collections): array
    {
        $versions = null;
        $props = [];

        foreach ($collections as $prop => $resolve) {
            $props[$prop] = function () use ($user, $prop, $resolve, &$versions): OnceProp {
                $versions ??= $this->collectionVersions->for($user);

                return Inertia::once($resolve)
                    ->as("{$prop}:{$user->id}:{$versions[$prop]}")
                    ->until(now()->addHour());
            };
        }

        return $props;
    }

    /**
     * @return array{resumesAt: ?string}|null
     */
    private function pausedSubscriptionFor(?User $user): ?array
    {
        $paused = $user?->pausedSubscription();

        return $paused === null ? null : ['resumesAt' => $paused->pause_resumes_at?->toIso8601String()];
    }

    /**
     * The demo login is prefilled for whoever asked for it (?demo=1) and for the
     * demo account itself, so it can sign back in after logging out.
     *
     * @return array{email: ?string, password: ?string}|null
     */
    private function demoCredentials(Request $request, ?User $user): ?array
    {
        $wantsDemo = $request->query('demo') === '1' || ($user?->isRestrictedDemoAccount() ?? false);

        if (! config('app.demo.enabled') || ! $wantsDemo) {
            return null;
        }

        return [
            'email' => config('app.demo.email'),
            'password' => config('app.demo.password'),
        ];
    }

    /**
     * @return array<string, bool>
     */
    protected function resolveFeatureFlags(): array
    {
        $user = request()->user();

        if (! $user) {
            return [
                'cashflow' => true,
                'fullImport' => false,
                'fullImportSettings' => false,
                'brokerImports' => false,
                'forecast' => false,
                'recurringInTransactions' => false,
            ];
        }

        // One query for every flag, however many of them get read below.
        Feature::for($user)->load([BrokerImports::class, Forecast::class, RecurringChargesInTransactions::class]);

        return [
            'cashflow' => true,
            // Two answers, because Settings keeps the page past the window for
            // as long as an import can still be undone, while starting one is
            // only offered inside it. The second costs a query once the window
            // is closed, and only the Settings menu reads it, so only Settings
            // pages pay for it — and, behind the Forecast flag, every page,
            // since the reorganised user menu lists the Settings pages too.
            'fullImport' => $user->canUseFullImport(),
            'fullImportSettings' => (request()->is('settings', 'settings/*') || Feature::for($user)->active(Forecast::class))
                && $user->canSeeFullImportSettings(),
            'brokerImports' => Feature::for($user)->active(BrokerImports::class),
            'forecast' => Feature::for($user)->active(Forecast::class),
            // Only with the forecast on too: its charges and their keep/drop
            // endpoints belong to the forecast.
            'recurringInTransactions' => Feature::for($user)->allAreActive([Forecast::class, RecurringChargesInTransactions::class]),
        ];
    }

    /**
     * The locale the client writes amounts and dates in — a full region like
     * `es-MX`, and deliberately NOT `app()->getLocale()`, which this prop used
     * to carry.
     *
     * The two diverge on purpose and both are right. `app()->getLocale()` names
     * the language `lang/` is translated into and has to stay two letters, or
     * `App::setLocale('es-MX')` sends the translator after a directory that does
     * not exist. This prop names the region, which is what decides where the
     * decimal separator goes and how a date is ordered — and a reader is allowed
     * to want the app in English with Mexican numbers.
     *
     * Nothing is lost by the swap: `i18n.ts` translates off the `translations`
     * prop and never reads this one. See `use-locale.ts`.
     */
    private function formatLocaleFor(Request $request, ?User $user): string
    {
        // A signed-out visitor has no row to have detected anything onto, so
        // the header is read for them on every request instead.
        return $user?->formatLocale()
            ?? $this->formatLocales->detectFromHeader($request->header('Accept-Language'), app()->getLocale());
    }

    /**
     * Every translation for the current locale, as a once prop: the file runs
     * to hundreds of kilobytes, and the client keeps it between visits instead
     * of being sent it again on each one. Keyed by the locale and the file's
     * modification time, so switching language or deploying new copy sends it
     * down again; the file is only read and decoded when it is. Shared behind
     * a closure, so the JSON endpoints this middleware also runs on never stat
     * the file.
     */
    private function translationsProp(): OnceProp
    {
        $locale = app()->getLocale();
        $translationFile = lang_path("{$locale}.json");
        $modifiedAt = file_exists($translationFile) ? filemtime($translationFile) : 0;

        return Inertia::once(fn (): array => $this->getTranslations($translationFile))
            ->as("translations:{$locale}:{$modifiedAt}");
    }

    /**
     * Get all translations in a locale file as a flat key-value array.
     *
     * @return array<string, string>
     */
    protected function getTranslations(string $translationFile): array
    {
        if (! file_exists($translationFile)) {
            return [];
        }

        return json_decode(file_get_contents($translationFile), true) ?? [];
    }
}
