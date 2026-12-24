<?php

use App\Features\Forecast;
use App\Http\Controllers\AccountController;
use App\Http\Controllers\AchievementController;
use App\Http\Controllers\Admin\IntegrationRequestController as AdminIntegrationRequestController;
use App\Http\Controllers\Admin\NewsletterController as AdminNewsletterController;
use App\Http\Controllers\Admin\NewsletterDeliveryController as AdminNewsletterDeliveryController;
use App\Http\Controllers\Admin\UserController as AdminUserController;
use App\Http\Controllers\AdminController;
use App\Http\Controllers\AgentDocsController;
use App\Http\Controllers\Ai\AiConsentController;
use App\Http\Controllers\Ai\CategorizationController;
use App\Http\Controllers\Ai\RuleSuggestionController;
use App\Http\Controllers\AiConnectorNoticeController;
use App\Http\Controllers\Auth\VerifyEmailController;
use App\Http\Controllers\BudgetController;
use App\Http\Controllers\CashflowController;
use App\Http\Controllers\ComparisonController;
use App\Http\Controllers\CreditCardDetailController;
use App\Http\Controllers\DashboardController;
use App\Http\Controllers\Dashboards\DashboardManagementController;
use App\Http\Controllers\Dashboards\DashboardWidgetController;
use App\Http\Controllers\Dashboards\DefaultDashboardController;
use App\Http\Controllers\DashboardSetupDismissalController;
use App\Http\Controllers\DocumentationController;
use App\Http\Controllers\EmailUnsubscribeController;
use App\Http\Controllers\Forecast\ForecastAccountSettingController;
use App\Http\Controllers\Forecast\ForecastEstimateController;
use App\Http\Controllers\Forecast\ForecastItemController;
use App\Http\Controllers\Forecast\ForecastItemDriftController;
use App\Http\Controllers\Forecast\ForecastRecurringChargeController;
use App\Http\Controllers\Forecast\ForecastRecurringKindController;
use App\Http\Controllers\Forecast\ForecastRecurringViewController;
use App\Http\Controllers\Forecast\ForecastReviewController;
use App\Http\Controllers\Forecast\ForecastSimulationController;
use App\Http\Controllers\Forecast\ForecastSpikeController;
use App\Http\Controllers\Forecast\ForecastStartOverController;
use App\Http\Controllers\ForecastAlertSnoozeController;
use App\Http\Controllers\ForecastController;
use App\Http\Controllers\IntegrationRequestController;
use App\Http\Controllers\IntegrationsController;
use App\Http\Controllers\LoanDetailController;
use App\Http\Controllers\MonthlySummaryController;
use App\Http\Controllers\MonthlySummaryShareController;
use App\Http\Controllers\NewsletterOpenController;
use App\Http\Controllers\NotificationController;
use App\Http\Controllers\OnboardingController;
use App\Http\Controllers\OnboardingImportLinkController;
use App\Http\Controllers\OpenBanking\AccountMappingController;
use App\Http\Controllers\OpenBanking\AuthorizationController;
use App\Http\Controllers\OpenBanking\BinanceController;
use App\Http\Controllers\OpenBanking\BitpandaController;
use App\Http\Controllers\OpenBanking\CoinbaseController;
use App\Http\Controllers\OpenBanking\ConnectionAccountController;
use App\Http\Controllers\OpenBanking\IndexaCapitalController;
use App\Http\Controllers\OpenBanking\InstitutionController;
use App\Http\Controllers\OpenBanking\InteractiveBrokersController;
use App\Http\Controllers\OpenBanking\KrakenController;
use App\Http\Controllers\OpenBanking\WiseController;
use App\Http\Controllers\RealEstateDetailController;
use App\Http\Controllers\ReEvaluateTransactionRulesController;
use App\Http\Controllers\RobotsController;
use App\Http\Controllers\SavingsGoalController;
use App\Http\Controllers\SecondOfferController;
use App\Http\Controllers\SitemapController;
use App\Http\Controllers\SubscriptionController;
use App\Http\Controllers\TransactionController;
use App\Http\Controllers\TransactionExportController;
use App\Http\Controllers\TransactionSplitController;
use App\Http\Controllers\TrialBannerDismissalController;
use App\Http\Controllers\UncategorizedPromptController;
use App\Http\Controllers\Widgets\WidgetDataController;
use App\Http\Controllers\Widgets\WidgetErrorController;
use App\Http\Controllers\Widgets\WidgetRevisionController;
use App\Http\Controllers\Widgets\WidgetStateController;
use App\Models\Bank;
use App\Support\Marketing\ComparisonPages;
use App\Support\Marketing\IntegrationsPage;
use App\Support\Marketing\MarketingContent;
use Illuminate\Foundation\Http\Middleware\PreventRequestForgery;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Route;
use Inertia\Inertia;
use Laravel\Pennant\Middleware\EnsureFeaturesAreActive;
use Symfony\Component\HttpFoundation\Response as SymfonyResponse;

Route::get('/', function () {
    $popularBanks = Cache::remember('popular-banks', now()->addDay(), function () {
        return Bank::query()
            ->whereNull('user_id')
            ->whereNotNull('logo')
            ->where('logo', '!=', '')
            ->withCount('accounts')
            ->withExists([
                'accounts as has_spanish_accounts' => fn ($query) => $query->whereHas(
                    'bankingConnection',
                    fn ($bankingConnectionQuery) => $bankingConnectionQuery->where('aspsp_country', 'ES')
                ),
            ])
            ->orderByDesc('accounts_count')
            ->orderByDesc('has_spanish_accounts')
            ->orderBy('name')
            ->limit(300)
            ->get(['name', 'logo'])
            ->map(fn (Bank $bank): array => [
                'name' => $bank->name,
                'logo' => $bank->logo,
            ])
            ->values()
            ->toArray();
    });

    return Inertia::render('welcome', [
        'canRegister' => config('auth.registration_enabled'),
        'popularBanks' => $popularBanks,
        'comparisonLinks' => ComparisonPages::index(app()->getLocale()),
        'integrationsLink' => IntegrationsPage::link(app()->getLocale()),
        'language' => app()->getLocale(),
    ]);
})->name('home');

Route::get('sitemap.xml', [SitemapController::class, 'index'])->name('sitemap');
Route::get('robots.txt', [RobotsController::class, 'index'])->name('robots');

/**
 * Domain ownership check for the ChatGPT app directory. It must return the bare
 * token and nothing else, so an unconfigured deploy 404s rather than serving an
 * empty body the verifier would read as a mismatched token.
 */
Route::get('.well-known/openai-apps-challenge', function (): Response {
    $token = (string) config('services.openai.apps_challenge');

    abort_if($token === '', 404);

    return response($token)->header('Content-Type', 'text/plain');
})->name('openai.apps-challenge');

Route::get('verify-email/{id}/{hash}', VerifyEmailController::class)
    ->middleware(['signed', 'throttle:6,1'])
    ->name('verification.verify.public');

Route::get('privacy', function () {
    return Inertia::render('privacy');
})->name('privacy');

Route::get('terms', function () {
    return Inertia::render('terms');
})->name('terms');

/**
 * The live design system: previews of the real components, for whoever builds
 * a screen. Public so it opens without an account, but kept out of search
 * engines and the sitemap, and linked only from the README.
 */
Route::get('design-system', function (Request $request): SymfonyResponse {
    return Inertia::render('design-system')
        ->toResponse($request)
        ->header('X-Robots-Tag', 'noindex, nofollow');
})->name('design-system');

/**
 * The documentation, and a Markdown twin of every page for agents. The `.md`
 * routes come first so a page slug never swallows the suffix, and slugs carry a
 * slash because a page nested under another page is addressed through it:
 * `documentation/transactions/import`.
 */
Route::get('documentation.md', [DocumentationController::class, 'markdown'])->name('documentation.index.markdown');
Route::get('documentation/{slug}.md', [DocumentationController::class, 'markdown'])
    ->where('slug', '[A-Za-z0-9_/-]+')
    ->name('documentation.markdown');
Route::get('documentation', [DocumentationController::class, 'show'])->name('documentation.index');
Route::get('documentation/{slug}', [DocumentationController::class, 'show'])
    ->where('slug', '[A-Za-z0-9_/-]+')
    ->name('documentation.show');

Route::get('llms.txt', [AgentDocsController::class, 'llms'])->name('llms');

/**
 * One URL per language, so a crawler can reach and index each one at a stable
 * address, and a Markdown twin of each for agents.
 */
foreach (MarketingContent::LOCALES as $marketingLocale) {
    $comparisonBase = MarketingContent::BASE_PATHS[$marketingLocale];
    $comparisonSlugs = ComparisonPages::slugs($marketingLocale);

    Route::get($comparisonBase.'/{slug}', [ComparisonController::class, 'show'])
        ->defaults('locale', $marketingLocale)
        ->whereIn('slug', $comparisonSlugs)
        ->name("comparison.{$marketingLocale}");

    Route::get($comparisonBase.'/{slug}.md', [ComparisonController::class, 'markdown'])
        ->defaults('locale', $marketingLocale)
        ->whereIn('slug', $comparisonSlugs)
        ->name("comparison.{$marketingLocale}.markdown");

    Route::get(IntegrationsPage::path($marketingLocale), [IntegrationsController::class, 'show'])
        ->defaults('locale', $marketingLocale)
        ->name("integrations.{$marketingLocale}");

    Route::get(IntegrationsPage::path($marketingLocale).'.md', [IntegrationsController::class, 'markdown'])
        ->defaults('locale', $marketingLocale)
        ->name("integrations.{$marketingLocale}.markdown");

    Route::get($marketingLocale === 'en' ? 'index.md' : "index.{$marketingLocale}.md", [AgentDocsController::class, 'landing'])
        ->defaults('locale', $marketingLocale)
        ->name("landing.markdown.{$marketingLocale}");
}

Route::middleware(['auth', 'verified'])->group(function () {
    Route::get('subscribe', [SubscriptionController::class, 'index'])->name('subscribe');
    Route::get('subscribe/checkout', [SubscriptionController::class, 'checkout'])->name('subscribe.checkout');
    Route::get('subscribe/success', [SubscriptionController::class, 'success'])->name('subscribe.success');
    Route::get('subscribe/cancel', [SubscriptionController::class, 'cancel'])->name('subscribe.cancel');
    Route::get('subscribe/free-plan', [SubscriptionController::class, 'freePlanConfirm'])->name('subscribe.free-plan.confirm');
    Route::post('subscribe/free-plan', [SubscriptionController::class, 'chooseFreePlan'])->name('subscribe.free-plan');
    Route::post('subscribe/free-plan/survey', [SubscriptionController::class, 'storeFreePlanSurvey'])->middleware('throttle:6,1')->name('subscribe.free-plan.survey');

    Route::middleware(['onboarded'])->group(function () {
        Route::get('onboarding', [OnboardingController::class, 'index'])->name('onboarding');
        Route::get('onboarding/sync-status', [OnboardingController::class, 'syncStatus'])->name('onboarding.sync-status');
        Route::get('onboarding/reveal', [OnboardingController::class, 'reveal'])->name('onboarding.reveal');
        Route::get('onboarding/summary', [OnboardingController::class, 'summary'])->name('onboarding.summary');
        Route::post('onboarding/answers', [OnboardingController::class, 'answers'])->name('onboarding.answers');
        Route::patch('onboarding/currency', [OnboardingController::class, 'currency'])->name('onboarding.currency');
        Route::post('onboarding/categorize', [OnboardingController::class, 'categorize'])->name('onboarding.categorize');
        Route::post('onboarding/target', [OnboardingController::class, 'target'])->name('onboarding.target');
        Route::post('onboarding/quick-expenses', [OnboardingController::class, 'quickExpenses'])->name('onboarding.quick-expenses');
        Route::post('onboarding/complete', [OnboardingController::class, 'complete'])->name('onboarding.complete');
        Route::post('onboarding/import-link', [OnboardingImportLinkController::class, 'store'])
            ->middleware('throttle:onboarding-import-link')
            ->name('onboarding.import-link.store');

        // The bell: what happened in the account, newest first. Opening a row
        // marks it read and lands on whatever it announced. Outside the paywall
        // on purpose: the bell is drawn wherever the app shell is, settings
        // included, so a reader without a subscription can still open a row —
        // and meets the paywall on the page it points to, not on the way there.
        // Named `list`/`read` rather than `index`/`show`: the settings screen
        // for email preferences already owns `notifications.index`.
        // Outside the paywall, like the bell: both are reached from chrome that
        // is drawn on every screen, settings included.
        Route::get('progress', [AchievementController::class, 'index'])->name('achievements.index');

        // One earned medal as a shareable PNG, in the shape and skin the reader
        // picked. `?preview=1` paints it instead of saving it, which is also
        // what warms the render before the share sheet opens.
        Route::get('progress/medal/{medal}/{format}/{theme}', [AchievementController::class, 'card'])
            ->where('medal', '[a-z_]+\.[0-9]+')
            ->name('achievements.card');

        // "Not now" on the categorize prompt. Beside the progress screen and
        // outside the paywall for the same reason the bell is: the prompt is
        // drawn wherever the app shell is, so silencing it has to be too.
        Route::post('progress/uncategorized/snooze', UncategorizedPromptController::class)
            ->name('achievements.uncategorized.snooze');

        // The second Pro offer, a row on the transactions list seen once after
        // a free user's first import. Outside the paywall like the snooze above.
        Route::get('subscribe/second-offer/backlog', [SecondOfferController::class, 'backlog'])
            ->name('subscribe.second-offer.backlog');
        Route::post('subscribe/second-offer/shown', [SecondOfferController::class, 'shown'])
            ->name('subscribe.second-offer.shown');

        // The trial-ending banner, drawn by the app shell.
        Route::post('trial-banner/dismiss', TrialBannerDismissalController::class)
            ->name('trial-banner.dismiss');

        Route::get('notifications', [NotificationController::class, 'index'])->name('notifications.list');
        Route::post('notifications/read-all', [NotificationController::class, 'readAll'])->name('notifications.read-all');
        Route::get('notifications/{notification}', [NotificationController::class, 'show'])->name('notifications.read');
    });

    // Where the emailed "import from your computer" link lands. Outside
    // `onboarded` on purpose: it decides itself whether that is the onboarding
    // or the app's importer. Signed, so only a link we sent opens it.
    Route::get('onboarding/import-link/{account}', [OnboardingImportLinkController::class, 'show'])
        ->middleware('signed')
        ->name('onboarding.import-link.show');

    // Accessible during onboarding for transaction import and categorization
    Route::post('transactions', [TransactionController::class, 'store'])->name('transactions.store');
    Route::patch('transactions/bulk', [TransactionController::class, 'bulkUpdate'])->name('transactions.bulk-update');
    Route::patch('transactions/{transaction}', [TransactionController::class, 'update'])->name('transactions.update');
    // The import previews offer to delete the estimates a file would double count.
    Route::delete('transactions/{transaction}', [TransactionController::class, 'destroy'])->name('transactions.destroy');

    // AI rule suggestions — accessible during onboarding (auto-apply) and after.
    // `block-shared` only bites on the mutating routes: consent means nothing
    // when everybody holds the credentials, and every generation is a paid model
    // call.
    Route::middleware('block-shared')->group(function () {
        Route::post('ai/consent', [AiConsentController::class, 'store'])->name('ai.consent.store');
        Route::post('ai/consent/dismiss', [AiConsentController::class, 'dismiss'])->name('ai.consent.dismiss');
        Route::delete('ai/consent', [AiConsentController::class, 'destroy'])->name('ai.consent.destroy');
        Route::get('ai/categorization/{jobId}/status', [CategorizationController::class, 'status'])->name('ai.categorization.status');
        Route::prefix('ai/rule-suggestions')->name('ai.rule-suggestions.')->group(function () {
            Route::get('/', [RuleSuggestionController::class, 'show'])->name('show');
            Route::post('generate', [RuleSuggestionController::class, 'generate'])->name('generate');
            Route::post('preview', [RuleSuggestionController::class, 'preview'])->name('preview');
            Route::post('accept', [RuleSuggestionController::class, 'accept'])->name('accept');
        });
    });

    // Integration requests — community board to propose and vote on bank integrations.
    Route::get('integration-requests/data', [IntegrationRequestController::class, 'data'])->name('integration-requests.data');
    Route::post('integration-requests', [IntegrationRequestController::class, 'store'])->name('integration-requests.store');
    Route::post('integration-requests/{integrationRequest}/vote', [IntegrationRequestController::class, 'vote'])->name('integration-requests.vote');
    Route::delete('integration-requests/{integrationRequest}/vote', [IntegrationRequestController::class, 'removeVote'])->name('integration-requests.vote.destroy');
});

Route::middleware(['auth', 'verified', 'onboarded', 'subscribed'])->group(function () {
    Route::get('dashboard', DashboardController::class)->name('dashboard');

    // "Hide" on the dashboard's "Finish setting up" card. Closed to the demo
    // and press accounts: hiding it there would hide it for everybody.
    Route::post('dashboard/setup/dismiss', DashboardSetupDismissalController::class)
        ->middleware('block-shared')
        ->name('dashboard.setup.dismiss');

    // The dashboard's AI Connector notice: whether an assistant is connected
    // yet, polled while the user connects one, and "Not interested", closed
    // to the shared accounts like the card above. No numeric throttle on the
    // poll: those share one counter per user, and it would use up the budget
    // of the billing routes.
    Route::get('dashboard/ai-connector/status', [AiConnectorNoticeController::class, 'status'])
        ->name('dashboard.ai-connector.status');
    Route::post('dashboard/ai-connector/dismiss', [AiConnectorNoticeController::class, 'dismiss'])
        ->middleware('block-shared')
        ->name('dashboard.ai-connector.dismiss');

    // The user's own dashboards and the system widgets placed on them. Writes
    // are closed to the demo and press accounts, whose dashboards everybody shares.
    Route::middleware('block-shared')->prefix('dashboards')->name('dashboards.')->group(function () {
        Route::post('/', [DashboardManagementController::class, 'store'])->name('store');
        Route::patch('reorder', [DashboardManagementController::class, 'reorder'])->name('reorder');
        Route::put('default', DefaultDashboardController::class)->name('default.update');
        Route::patch('{dashboard}', [DashboardManagementController::class, 'update'])->name('update');
        Route::delete('{dashboard}', [DashboardManagementController::class, 'destroy'])->name('destroy');

        Route::scopeBindings()->prefix('{dashboard}/widgets')->name('widgets.')->group(function () {
            Route::post('/', [DashboardWidgetController::class, 'store'])->name('store');
            Route::patch('reorder', [DashboardWidgetController::class, 'reorder'])->name('reorder');
            Route::patch('{widget}', [DashboardWidgetController::class, 'update'])->name('update');
            Route::delete('{widget}', [DashboardWidgetController::class, 'destroy'])->name('destroy');
        });
    });

    // The widgets the user's agent writes: their data, read from the saved
    // manifest through the widget gateway, the runtime errors they raise and
    // going back to an earlier revision, and the state the user writes from them.
    // A lazy data call is read on its own, when the widget loads it.
    Route::get('dashboards/{dashboard}/widgets/data', [WidgetDataController::class, 'dashboard'])->name('dashboards.widgets.data');
    Route::prefix('widgets/{widget}')->name('widgets.')->group(function () {
        Route::get('data', [WidgetDataController::class, 'show'])->name('data');
        Route::get('data/{key}', [WidgetDataController::class, 'lazy'])->name('data.lazy');
        Route::middleware('block-shared')->group(function () {
            Route::post('errors', [WidgetErrorController::class, 'store'])->middleware('throttle:widget-errors')->name('errors.store');
            Route::post('revert', [WidgetRevisionController::class, 'revert'])->name('revert');
            Route::patch('state', [WidgetStateController::class, 'update'])->middleware('throttle:widget-state')->name('state.update');
        });
    });

    // The monthly summaries a reader can look back at, and the cards they can
    // share. Behind the same feature flag as the email that produces them.
    Route::get('summaries', [MonthlySummaryController::class, 'index'])->name('monthly-summaries.index');
    Route::get('summaries/{summary}', [MonthlySummaryController::class, 'show'])->name('monthly-summaries.show');
    Route::get('summaries/{summary}/card/{card}/{format}/{theme}', [MonthlySummaryController::class, 'card'])->name('monthly-summaries.card');
    Route::post('summaries/{summary}/share', [MonthlySummaryController::class, 'share'])->name('monthly-summaries.share');
    Route::delete('summaries/{summary}/share', [MonthlySummaryController::class, 'revoke'])->name('monthly-summaries.share.destroy');
    Route::post('summaries/{summary}/dismiss', [MonthlySummaryController::class, 'dismiss'])->name('monthly-summaries.dismiss');
    // Renders the dashboard with the integration-requests drawer opened on top.
    Route::get('integration-requests', [IntegrationRequestController::class, 'index'])->name('integration-requests.index');
    Route::get('cashflow', CashflowController::class)->name('cashflow');
    // The cash-flow forecast, behind its flag: 404 without it.
    Route::middleware(EnsureFeaturesAreActive::using(Forecast::class))->group(function () {
        Route::get('forecast', [ForecastController::class, 'index'])->name('forecast.index');
        Route::post('forecast/items', [ForecastItemController::class, 'store'])->name('forecast.items.store');
        Route::patch('forecast/items/{item}', [ForecastItemController::class, 'update'])->name('forecast.items.update');
        Route::delete('forecast/items/{item}', [ForecastItemController::class, 'destroy'])->name('forecast.items.destroy');
        Route::post('forecast/items/{item}/drift', [ForecastItemDriftController::class, 'store'])->name('forecast.items.drift');
        Route::post('forecast/estimates', [ForecastEstimateController::class, 'store'])->name('forecast.estimates.store');
        Route::post('forecast/simulation', [ForecastSimulationController::class, 'store'])->name('forecast.simulation.store');
        Route::post('forecast/simulation/apply', [ForecastSimulationController::class, 'apply'])->name('forecast.simulation.apply');
        Route::post('forecast/simulation/keep', [ForecastSimulationController::class, 'keep'])->name('forecast.simulation.keep');
        Route::post('forecast/simulation/items/{item}', [ForecastSimulationController::class, 'storeChange'])->name('forecast.simulation.items.store');
        Route::post('forecast/simulation/items/{item}/keep', [ForecastSimulationController::class, 'keepChange'])->name('forecast.simulation.items.keep');
        Route::delete('forecast/simulation', [ForecastSimulationController::class, 'destroy'])->name('forecast.simulation.destroy');
        Route::post('forecast/spikes/{transaction}', [ForecastSpikeController::class, 'store'])->name('forecast.spikes.store');
        Route::patch('forecast/accounts/{account}', [ForecastAccountSettingController::class, 'update'])->name('forecast.accounts.update');
        Route::post('forecast/review', [ForecastReviewController::class, 'store'])->name('forecast.review.store');
        Route::post('forecast/start-over', [ForecastStartOverController::class, 'store'])->name('forecast.start-over');
        Route::post('forecast/alerts/{alert}/snooze', [ForecastAlertSnoozeController::class, 'store'])->name('forecast.alerts.snooze');
    });
    // The Transactions page's "Recurring charges" panel, open to every
    // signed-in user: outside the Forecast group on purpose. Its writes are
    // closed to the demo and press accounts, whose charges everybody shares.
    // Classifying a recurring charge: the panel does it.
    Route::put('forecast/recurring-charges/kinds', [ForecastRecurringKindController::class, 'update'])
        ->middleware('block-shared')
        ->name('forecast.recurring-charges.kinds.update');
    // One charge's last 12 months, loaded when the panel opens it.
    Route::get('forecast/recurring-charges/{key}', [ForecastRecurringChargeController::class, 'show'])
        ->where('key', '[0-9a-f]{40}')
        ->name('forecast.recurring-charges.show');

    // Opening the Transactions page's panel: the charges it shows are seen.
    Route::post('forecast/recurring-charges/views', [ForecastRecurringViewController::class, 'store'])
        ->middleware('block-shared')
        ->name('forecast.recurring-charges.views.store');

    Route::get('accounts', [AccountController::class, 'index'])->name('accounts.list');
    Route::patch('accounts/reorder', [AccountController::class, 'reorder'])->name('accounts.reorder');
    Route::patch('accounts/{account}/visibility', [AccountController::class, 'updateVisibility'])->name('accounts.visibility');
    Route::patch('accounts/{account}/archived', [AccountController::class, 'updateArchived'])->name('accounts.archived');
    Route::get('accounts/{account}', [AccountController::class, 'show'])->name('accounts.show');
    Route::patch('accounts/{account}/real-estate-detail', [RealEstateDetailController::class, 'update'])->name('accounts.real-estate-detail.update');
    Route::patch('accounts/{account}/loan-detail', [LoanDetailController::class, 'update'])->name('accounts.loan-detail.update');
    Route::patch('accounts/{account}/credit-card-detail', [CreditCardDetailController::class, 'update'])->name('accounts.credit-card-detail.update');
    Route::delete('accounts/{account}/credit-card-detail', [CreditCardDetailController::class, 'destroy'])->name('accounts.credit-card-detail.destroy');

    Route::get('transactions', [TransactionController::class, 'index'])->name('transactions.index');
    Route::get('transactions/categorize', [TransactionController::class, 'categorize'])->name('transactions.categorize');
    Route::post('transactions/export', TransactionExportController::class)
        ->middleware('throttle:transaction-export')
        ->name('transactions.export');
    Route::post('transactions/re-evaluate-rules', [ReEvaluateTransactionRulesController::class, 'bulk'])->name('transactions.re-evaluate-rules.bulk');
    Route::get('transactions/re-evaluate-rules/status/{jobId}', [ReEvaluateTransactionRulesController::class, 'status'])->name('transactions.re-evaluate-rules.status');
    Route::post('transactions/{transaction}/re-evaluate-rules', [ReEvaluateTransactionRulesController::class, 'single'])->name('transactions.re-evaluate-rules.single');
    Route::post('transactions/{transaction}/split', [TransactionSplitController::class, 'store'])->name('transactions.split.store');
    Route::delete('transactions/{transaction}/split', [TransactionSplitController::class, 'destroy'])->name('transactions.split.destroy');
});

// The bank authorization callback is intentionally unauthenticated: iOS PWAs hand the
// redirect back to Safari where the app session does not exist. The connection is
// resolved from the signed state token EnableBanking echoes back instead.
Route::get('open-banking/callback', [AuthorizationController::class, 'callback'])
    ->middleware(['throttle:30,1', 'open-banking'])
    ->name('open-banking.callback');

// Open-banking routes are accessible without the onboarded/subscribed middleware
// so that users can connect their bank during the onboarding flow.
//
// `block-shared` keeps a real bank off an account whose credentials are public:
// whoever authorised it would leave their own movements on display to everybody
// else holding them, and it burns paid EnableBanking quota.
Route::middleware(['auth', 'verified', 'block-shared'])->prefix('open-banking')->group(function () {
    // Only EnableBanking can serve these, so they are off on an install with no
    // credentials for it. Everything outside this inner group — the mapping
    // screens and the API-key providers below — is provider-agnostic and stays.
    // `institutions` is deliberately not in here: it answers with an empty
    // catalogue instead, which is what keeps the brokers listed in the picker.
    Route::middleware('open-banking')->group(function () {
        Route::post('authorize', [AuthorizationController::class, 'store'])->name('open-banking.authorize');
        Route::post('connections/{connection}/reauthorize', [AuthorizationController::class, 'reauthorize'])->name('open-banking.reauthorize');
        Route::get('connections/{connection}/reconnect', [AuthorizationController::class, 'reconnect'])->name('open-banking.reconnect');
    });

    Route::get('institutions', [InstitutionController::class, 'index'])->name('open-banking.institutions');
    Route::get('connections/{connection}/map-accounts', [AccountMappingController::class, 'show'])->name('open-banking.map-accounts');
    Route::post('connections/{connection}/map-accounts', [AccountMappingController::class, 'store'])->name('open-banking.map-accounts.store');
    Route::get('connections/{connection}/accounts', [ConnectionAccountController::class, 'index'])->name('open-banking.connection-accounts.index');
    Route::post('connections/{connection}/accounts/map', [ConnectionAccountController::class, 'map'])->name('open-banking.connection-accounts.map');
    Route::post('connections/{connection}/accounts/{account}/unlink', [ConnectionAccountController::class, 'unlink'])->name('open-banking.connection-accounts.unlink');
    Route::post('indexa-capital/connect', [IndexaCapitalController::class, 'store'])->name('open-banking.indexa-capital.connect');
    Route::post('binance/connect', [BinanceController::class, 'store'])->name('open-banking.binance.connect');
    Route::post('bitpanda/connect', [BitpandaController::class, 'store'])->name('open-banking.bitpanda.connect');
    Route::post('kraken/connect', [KrakenController::class, 'store'])->name('open-banking.kraken.connect');
    Route::post('coinbase/connect', [CoinbaseController::class, 'store'])
        ->name('open-banking.coinbase.connect');
    Route::post('wise/connect', [WiseController::class, 'store'])
        ->name('open-banking.wise.connect');
    Route::post('interactive-brokers/connect', [InteractiveBrokersController::class, 'store'])
        ->name('open-banking.interactive-brokers.connect');
});

Route::middleware(['auth', 'verified', 'onboarded', 'subscribed'])->group(function () {
    Route::get('budgets', [BudgetController::class, 'index'])->name('budgets.index');
    Route::post('budgets', [BudgetController::class, 'store'])->name('budgets.store');
    Route::get('budgets/{budget}', [BudgetController::class, 'show'])->name('budgets.show');
    Route::patch('budgets/{budget}', [BudgetController::class, 'update'])->name('budgets.update');
    Route::delete('budgets/{budget}', [BudgetController::class, 'destroy'])->name('budgets.destroy');
    Route::post('budgets/{budget}/archive', [BudgetController::class, 'archive'])->name('budgets.archive');
    Route::patch('planning/reorder', [BudgetController::class, 'reorder'])->name('planning.reorder');

    Route::post('savings-goals', [SavingsGoalController::class, 'store'])->name('savings-goals.store');
    Route::get('savings-goals/{savingsGoal}', [SavingsGoalController::class, 'show'])->name('savings-goals.show');
    Route::patch('savings-goals/{savingsGoal}', [SavingsGoalController::class, 'update'])->name('savings-goals.update');
    Route::put('savings-goals/{savingsGoal}/counting', [SavingsGoalController::class, 'updateCounting'])->name('savings-goals.counting.update');
    Route::put('savings-goals/{savingsGoal}/transactions', [SavingsGoalController::class, 'syncTransactions'])->name('savings-goals.transactions.sync');
    Route::delete('savings-goals/{savingsGoal}', [SavingsGoalController::class, 'destroy'])->name('savings-goals.destroy');
    Route::post('savings-goals/{savingsGoal}/archive', [SavingsGoalController::class, 'archive'])->name('savings-goals.archive');
});

// Internal tools, for the ADMIN_EMAIL account only. Deliberately outside
// `onboarded` and `subscribed`: neither says anything about being an admin.
Route::middleware(['auth', 'verified', 'admin'])->group(function () {
    Route::get('admin', [AdminController::class, 'index'])->name('admin.index');
    Route::get('admin/users', [AdminUserController::class, 'index'])->name('admin.users.index');
    Route::get('admin/integration-requests', [AdminIntegrationRequestController::class, 'index'])->name('admin.integration-requests.index');
    Route::get('admin/commands', [AdminController::class, 'commands'])->name('admin.commands.index');
    Route::post('admin/run', [AdminController::class, 'run'])->name('admin.run');
    Route::patch('admin/integration-requests/{integrationRequest}', [AdminIntegrationRequestController::class, 'update'])->name('admin.integration-requests.update');
    Route::get('admin/newsletters', [AdminNewsletterController::class, 'index'])->name('admin.newsletters.index');
    Route::get('admin/newsletters/create', [AdminNewsletterController::class, 'create'])->name('admin.newsletters.create');
    Route::post('admin/newsletters', [AdminNewsletterController::class, 'store'])->name('admin.newsletters.store');
    Route::post('admin/newsletters/preview', [AdminNewsletterDeliveryController::class, 'preview'])->name('admin.newsletters.preview');
    Route::get('admin/newsletters/{newsletter}', [AdminNewsletterController::class, 'show'])->name('admin.newsletters.show');
    Route::put('admin/newsletters/{newsletter}', [AdminNewsletterController::class, 'update'])->name('admin.newsletters.update');
    Route::delete('admin/newsletters/{newsletter}', [AdminNewsletterController::class, 'destroy'])->name('admin.newsletters.destroy');
    Route::post('admin/newsletters/{newsletter}/test', [AdminNewsletterDeliveryController::class, 'test'])->name('admin.newsletters.test');
    Route::post('admin/newsletters/{newsletter}/send', [AdminNewsletterDeliveryController::class, 'send'])->name('admin.newsletters.send');
    Route::post('admin/newsletters/{newsletter}/unschedule', [AdminNewsletterDeliveryController::class, 'unschedule'])->name('admin.newsletters.unschedule');
});

require __DIR__.'/settings.php';

// A shared card's public page. It exists only once the owner has asked for a
// link, carries the picture and a route back to the product, and nothing else.
Route::get('s/{token}', MonthlySummaryShareController::class)
    ->where('token', '[A-Za-z0-9]{20,64}')
    ->name('monthly-summaries.shared');

// One-click unsubscribe. GET for the footer link, POST for RFC 8058 clients
// that unsubscribe from the mailbox without a browser. Which preference the
// link switches off is fixed by the route, never read from the query string.
// The signature is the authorisation, so there is no CSRF check: a mailbox
// provider's one-click POST carries no token and would otherwise get a 419.
Route::match(['get', 'post'], 'unsubscribe/monthly-summary/{user}', EmailUnsubscribeController::class)
    ->defaults('preference', 'monthly_summary')
    ->middleware('signed')
    ->withoutMiddleware(PreventRequestForgery::class)
    ->name('monthly-summaries.unsubscribe');

Route::match(['get', 'post'], 'unsubscribe/achievements/{user}', EmailUnsubscribeController::class)
    ->defaults('preference', 'achievements')
    ->middleware('signed')
    ->withoutMiddleware(PreventRequestForgery::class)
    ->name('achievements.unsubscribe');

Route::match(['get', 'post'], 'unsubscribe/marketing/{user}', EmailUnsubscribeController::class)
    ->defaults('preference', 'marketing')
    ->middleware('signed')
    ->withoutMiddleware(PreventRequestForgery::class)
    ->name('marketing.unsubscribe');

// A newsletter's open pixel. Signed per recipient, but checked in the
// controller rather than by `signed`: a mail client must always get the GIF,
// never a 403. Outside the `web` group so a hit starts no session, sets no
// cookie and needs no CSRF token.
Route::get('newsletters/open/{recipientId}', NewsletterOpenController::class)
    ->withoutMiddleware('web')
    ->name('newsletters.open');
