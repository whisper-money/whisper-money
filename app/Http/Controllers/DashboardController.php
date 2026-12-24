<?php

namespace App\Http\Controllers;

use App\Models\Account;
use App\Models\Dashboard;
use App\Models\DashboardWidget;
use App\Models\User;
use App\Models\WidgetDefinition;
use App\Models\WidgetRevision;
use App\Services\AccountMetricsService;
use App\Services\AiConnector\ConnectorNotice;
use App\Services\CashflowSummaryService;
use App\Services\CategorySpendingService;
use App\Services\CreditCards\CreditCardStatementService;
use App\Services\Dashboards\FirstDashboardState;
use App\Services\Dashboards\SetupChecklist;
use App\Services\Forecast\ForecastAudience;
use App\Services\Forecast\ForecastDashboardAlert;
use App\Services\LabelSpendingService;
use App\Services\MonthlySummary\ReportPresenter;
use App\Services\OnboardingSummaryService;
use App\Services\PeriodComparator;
use App\Services\SavingsGoals\CurrentMonthSavings;
use Illuminate\Http\Request;
use Inertia\Inertia;
use Inertia\Response;

class DashboardController extends Controller
{
    /** The `?dashboard=` value that opens the system dashboard, whatever the default is; the picker's `SYSTEM_DASHBOARD_QUERY`. */
    private const SYSTEM_DASHBOARD = 'system';

    public function __construct(
        private AccountMetricsService $accountMetricsService,
        private CategorySpendingService $categorySpendingService,
        private LabelSpendingService $labelSpendingService,
        private CashflowSummaryService $summaries,
        private ReportPresenter $presenter,
        private CreditCardStatementService $creditCardStatementService,
        private CurrentMonthSavings $currentMonthSavings,
        private OnboardingSummaryService $onboardingSummary,
        private SetupChecklist $setupChecklist,
        private FirstDashboardState $firstDashboardState,
        private ForecastDashboardAlert $forecastAlert,
        private ForecastAudience $forecastAudience,
        private ConnectorNotice $connectorNotice,
    ) {}

    public function __invoke(Request $request): Response
    {
        return Inertia::render('dashboard', [
            // The user's own dashboards, for the picker. Deferred with the page's
            // data: the first paint only needs the dashboard on screen, and the
            // list rides the follow-up request the page already makes.
            'dashboards' => Inertia::defer(fn (): array => $request->user()->dashboards()
                ->orderBy('position')
                ->orderBy('created_at')
                ->get(['id', 'name', 'position'])
                ->toArray(), 'dashboard'),
            // The dashboard on screen, with its widgets. Null is the system
            // dashboard, which the page still draws until the picker ships.
            // Off the paid plan Overview opens whatever the user picked, so none
            // is starred; the choice is kept for when they are back on it.
            'defaultDashboardId' => fn (): ?string => $request->user()->can('create', Dashboard::class)
                ? $request->user()->default_dashboard_id
                : null,
            'selectedDashboard' => function () use ($request): ?array {
                $dashboard = $this->selectedDashboard($request);

                return $dashboard === null ? null : $this->presentDashboard($dashboard);
            },
            // The user widgets on the dashboard on screen, by id: the module to
            // run, the manifest, the revisions to go back to and the last error.
            // Deferred: the compiled modules are the heaviest part of the page.
            // Off the paid plan none: the page draws a blurred placeholder in
            // each widget's place, and no widget code reaches the browser.
            'userWidgets' => Inertia::defer(function () use ($request): array {
                $dashboard = $this->selectedDashboard($request);

                if ($dashboard === null || ! $request->user()->can('readWidgetData', $dashboard)) {
                    return [];
                }

                return $this->presentUserWidgets($dashboard);
            }, 'dashboard'),
            // Every widget the user's agent wrote, for edit mode to place:
            // names and sizes only, the modules load once placed. Only edit
            // mode reads it, and edit mode is behind the plan.
            'widgetDefinitions' => Inertia::defer(fn (): array => $request->user()->can('create', Dashboard::class)
                ? $this->presentWidgetDefinitions($request->user())
                : [], 'dashboard'),
            // The window the top labels card reports on, so its links and
            // drill-downs ask for the same days the server summed.
            'spendingWindow' => fn (): array => $this->lastThirtyDays($request->user())->toDateStrings(),
            'monthlySummary' => Inertia::defer(fn () => $this->latestSummary($request), 'dashboard'),
            // The "Finish setting up" card the system dashboard opens with in the
            // first days after onboarding, or null when there is none to draw.
            'setupChecklist' => Inertia::defer(fn () => $this->setupChecklist->for($request->user()), 'dashboard'),
            // What the system dashboard has instead of real movements: only the
            // onboarding estimates, or only balances. Null once there is one, and
            // on a dashboard of the user's own. Not deferred: it decides the
            // header and which cards are drawn, so it is there on the first
            // paint rather than swapping them under the reader.
            'firstDashboardState' => fn (): ?array => $this->selectedDashboard($request) === null
                ? $this->firstDashboardState->for($request->user())
                : null,
            'netWorthEvolution' => Inertia::defer(fn () => $this->getNetWorthEvolution($request), 'dashboard'),
            'topCategories' => Inertia::defer(fn () => $this->getTopCategories($request), 'dashboard'),
            'topLabels' => Inertia::defer(fn () => $this->getTopLabels($request), 'dashboard'),
            'cashflowSummary' => Inertia::defer(fn () => $this->getCashflowSummary($request), 'dashboard'),
            'spendingLimit' => Inertia::defer(fn () => $this->getSpendingLimit($request), 'dashboard'),
            'creditCardUsage' => Inertia::defer(fn () => $this->getCreditCardUsage($request), 'dashboard'),
            'monthlySavingsGoals' => Inertia::defer(fn () => $this->currentMonthSavings->runningGoals($request->user()), 'dashboard'),
            'monthlySavingsLastMonth' => Inertia::defer(fn () => $this->currentMonthSavings->lastMonth($request->user()), 'dashboard'),
            ...$this->forecastProps($request),
            ...$this->aiConnectorNoticeProps($request),
        ]);
    }

    /**
     * Behind the AiConnectorNotice flag, the notice about connecting an AI
     * assistant; without the flag, no prop at all. Only the system dashboard
     * draws it, so on a dashboard of the user's own it is not computed. In a
     * request of its own: six months of foreign movements may have rates to
     * fetch, and no other card should wait for them.
     *
     * @return array<string, mixed>
     */
    private function aiConnectorNoticeProps(Request $request): array
    {
        if (! $this->connectorNotice->isActive($request->user())) {
            return [];
        }

        return [
            'aiConnectorNotice' => Inertia::defer(fn (): ?array => $this->selectedDashboard($request) === null
                ? $this->connectorNotice->for($request->user())
                : null, 'ai-connector-notice'),
        ];
    }

    /**
     * Behind the Forecast flag, the warning the dashboard opens with when an
     * account is about to run short; without the flag, no prop at all. Not
     * deferred: it is one indexed read of the stored alerts, and arriving
     * after the first paint it would push the whole dashboard down.
     *
     * @return array<string, mixed>
     */
    private function forecastProps(Request $request): array
    {
        if (! $this->forecastAudience->isActive($request->user())) {
            return [];
        }

        return [
            'forecastAlert' => fn (): ?array => $this->forecastAlert->for($request->user()),
        ];
    }

    /**
     * The dashboard asked for in `?dashboard=`, else the user's default. Null
     * is the system dashboard. A link to a dashboard that was deleted, or that
     * is not the user's, falls back to the default rather than a 404: an old
     * bookmark should still open the app. Without the paid plan the default
     * is the system dashboard again, whatever the user picked.
     * `?dashboard=system` opens the system dashboard even when the default is
     * one of the user's: without it the picker could not get back to it.
     */
    private function selectedDashboard(Request $request): ?Dashboard
    {
        $user = $request->user();
        $requested = $request->query('dashboard');

        if ($requested === self::SYSTEM_DASHBOARD) {
            return null;
        }

        if (is_string($requested) && $requested !== '') {
            $dashboard = $user->dashboards()->find($requested);

            if ($dashboard !== null) {
                return $dashboard;
            }
        }

        return $user->can('create', Dashboard::class) ? $user->defaultDashboard : null;
    }

    /**
     * @return array{id: string, name: string, widgets: list<array{id: string, system_widget: string|null, widget_definition_id: string|null, position: int, width: string, height: string, config: array<string, mixed>|null}>}
     */
    private function presentDashboard(Dashboard $dashboard): array
    {
        return [
            'id' => $dashboard->id,
            'name' => $dashboard->name,
            'widgets' => $dashboard->widgets()
                ->orderBy('position')
                ->get()
                ->map(fn (DashboardWidget $widget): array => [
                    'id' => $widget->id,
                    'system_widget' => $widget->system_widget?->value,
                    'widget_definition_id' => $widget->widget_definition_id,
                    'position' => $widget->position,
                    'width' => $widget->width->value,
                    'height' => $widget->height->value,
                    'config' => $widget->config,
                ])
                ->values()
                ->all(),
        ];
    }

    /**
     * @return array<string, array{id: string, name: string, revision: int, js: string, manifest: array<string, mixed>, state: object, last_error: array<string, mixed>|null, last_error_at: string|null, revisions: list<array{number: int, created_via: string, restored_from: int|null, created_at: string|null}>}>
     */
    private function presentUserWidgets(Dashboard $dashboard): array
    {
        return WidgetDefinition::query()
            ->onDashboard($dashboard)
            ->with(['revisions' => fn ($query) => $query->orderByDesc('number')->select(['id', 'widget_definition_id', 'number', 'created_via', 'restored_from', 'created_at'])])
            ->get()
            ->mapWithKeys(fn (WidgetDefinition $widget): array => [$widget->id => [
                'id' => $widget->id,
                'name' => $widget->name,
                'revision' => $widget->revision,
                'js' => $widget->compiled_js,
                'manifest' => $widget->manifest,
                'state' => (object) $widget->stateValues(),
                'last_error' => $widget->last_error,
                'last_error_at' => $widget->last_error_at?->toIso8601String(),
                'revisions' => $widget->revisions->map(fn (WidgetRevision $revision): array => [
                    'number' => $revision->number,
                    'created_via' => $revision->created_via->value,
                    'restored_from' => $revision->restored_from,
                    'created_at' => $revision->created_at?->toIso8601String(),
                ])->values()->all(),
            ]])
            ->all();
    }

    /**
     * @return list<array{id: string, name: string, size: array{width: string, height: string, allowed_widths?: list<string>, allowed_heights?: list<string>}}>
     */
    private function presentWidgetDefinitions(User $user): array
    {
        return $user->widgetDefinitions()
            ->orderBy('name')
            ->get(['id', 'name', 'manifest'])
            ->map(fn (WidgetDefinition $widget): array => [
                'id' => $widget->id,
                'name' => $widget->name,
                'size' => $widget->manifest['size'],
            ])
            ->values()
            ->all();
    }

    /**
     * The newest sent summary, for the notice at the top of the dashboard.
     *
     * Deferred with the rest of the page's data: a notice is not worth two
     * queries on the first paint, and it rides the follow-up request the
     * dashboard already makes rather than adding one of its own.
     *
     * One notice at most, and only for the newest month. Dismissing it hides
     * the notice entirely rather than surfacing an older undismissed month:
     * "your February summary is ready" in April reads as a bug, not a reminder.
     *
     * @return array<string, mixed>|null
     */
    private function latestSummary(Request $request): ?array
    {
        $summary = $request->user()->monthlySummaries()
            ->whereNotNull('sent_at')
            ->orderByDesc('period')
            ->first();

        if ($summary === null || $summary->dismissed_at !== null) {
            return null;
        }

        $locale = app()->getLocale();

        return [
            'id' => $summary->id,
            'monthLabel' => $summary->periodStart()->locale($locale)->isoFormat('MMMM'),
            'headline' => $this->presenter->headline($summary, $locale),
        ];
    }

    /**
     * The last 12 months up to the user's own current month, not the server's
     * UTC one: at 21:00 on 31 October in Buenos Aires the server is already in
     * November, and the chart would end on a November that repeats October.
     *
     * Months before an account's first balance or movement read null, so the
     * chart leaves them empty instead of repeating its first figure.
     */
    private function getNetWorthEvolution(Request $request): array
    {
        $user = $request->user();
        $today = $user->localToday();
        $start = $today->copy()->subMonths(12);
        $end = $today->copy()->endOfDay();

        $accounts = Account::query()
            ->where('user_id', $user->id)
            ->with(['bank:id,name,logo', 'realEstateDetail:account_id,linked_loan_account_id'])
            ->withMin('balances', 'balance_date')
            ->withMin('transactions', 'transaction_date')
            ->orderBy('position')
            ->orderBy('name')
            ->get();

        $evolution = $this->accountMetricsService->getNetWorthEvolution($user->currency_code, $accounts, $start, $end, $today, unknownAsNull: true);
        $accountsById = $accounts->keyBy('id');
        $evolution['accounts'] = collect($evolution['accounts'])
            ->map(fn (array $config, string $id): array => [
                ...$config,
                'balance_since' => $this->dayOf($accountsById->get($id)?->balances_min_balance_date),
                'tracked_since' => $this->trackedSince($accountsById->get($id)),
            ]);

        return $evolution;
    }

    /**
     * The first day the account's balance is known for, so a card only
     * compares against a month it has figures for. A recorded balance is what
     * makes it known; movements older than it carry it further back. Null when
     * no balance was ever recorded: the card asks for one instead of showing 0.
     */
    private function trackedSince(?Account $account): ?string
    {
        $firstBalance = $this->dayOf($account?->balances_min_balance_date);
        $firstMovement = $this->dayOf($account?->transactions_min_transaction_date);

        if ($firstBalance === null) {
            return null;
        }

        return $firstMovement !== null ? min($firstBalance, $firstMovement) : $firstBalance;
    }

    /**
     * A `withMin()` date as `YYYY-MM-DD`, whatever the driver returned it as.
     */
    private function dayOf(mixed $value): ?string
    {
        return $value === null ? null : substr((string) $value, 0, 10);
    }

    /**
     * What is in use of each live credit card, keyed by account id, which its
     * dashboard card shows instead of a balance.
     *
     * @return array<string, array<string, mixed>>
     */
    private function getCreditCardUsage(Request $request): array
    {
        return collect($this->creditCardStatementService->liveUsageFor($request->user()))
            ->mapWithKeys(fn (array $card): array => [$card['account']->id => $card['usage']])
            ->all();
    }

    /**
     * Where the owner's current month went, on the same days and by the same
     * rules as the cashflow card beside it, so its rows add up to that card's
     * expense: the categories, then what has no category yet. Compared with
     * the month before. `through` is the owner's today, for the card's
     * "1 – 24 Nov" label. Onboarding estimates are left out, so while the
     * month holds any the two cards' totals differ, which the card is told.
     *
     * @return array{period: array{from: string, to: string, through: string}, total: int, categories: list<array<string, mixed>>, uncategorized: array{amount: int, count: int}, leaves_out_estimates: bool}
     */
    private function getTopCategories(Request $request): array
    {
        $user = $request->user();
        $today = $user->localToday();
        $period = new PeriodComparator($today->copy()->startOfMonth(), $today->copy()->endOfMonth());

        $spending = $this->categorySpendingService->comparedExpense($user, $period);

        return [
            'period' => [...$period->toDateStrings(), 'through' => $today->toDateString()],
            'total' => $spending['total'],
            'categories' => $spending['categories'],
            'uncategorized' => [
                'amount' => $spending['uncategorized'],
                'count' => $this->categorySpendingService->uncategorizedExpenseCount($user, $period),
            ],
            'leaves_out_estimates' => $this->categorySpendingService->hasEstimates($user, $period),
        ];
    }

    private function getTopLabels(Request $request): array
    {
        return $this->labelSpendingService->topForPeriod(
            $request->user()->id,
            $this->lastThirtyDays($request->user()),
        );
    }

    /**
     * The owner's current month, read on their own clock: at 21:00 on 31
     * October in Buenos Aires the server is already in November, and the card
     * would show an empty November instead of the month still in progress.
     */
    private function getCashflowSummary(Request $request): array
    {
        $user = $request->user();
        $today = $user->localToday();
        $period = new PeriodComparator($today->copy()->startOfMonth(), $today->copy()->endOfMonth());

        return $this->summaries->forComparedPeriods($user->id, $user->currency_code, $period, $period->previous());
    }

    /**
     * The monthly spending limit the user set as their first target in the
     * onboarding: the catch-all budget's period in progress, for the row under
     * the cashflow card. Spent is what the budget itself counts, so the figure
     * matches the budget page rather than the card's own expense total, which
     * also includes what other budgets track. Null without a running catch-all
     * budget or a period covering today.
     *
     * @return array{budget_id: string, allocated: int, spent: int, days_left: int}|null
     */
    private function getSpendingLimit(Request $request): ?array
    {
        $user = $request->user();
        $period = $this->onboardingSummary->catchAllPeriod($user);

        if ($period === null) {
            return null;
        }

        return [
            'budget_id' => $period->budget_id,
            'allocated' => $period->allocated_amount,
            'spent' => $period->spentAmount(),
            // Whole days after today, so the period's last day reads as none left.
            'days_left' => (int) $user->localToday()->diffInDays($period->end_date->copy()->startOfDay()),
        ];
    }

    /**
     * The 30 days ending on the owner's today ({@see User::localToday()}), both
     * ends included, for the top labels card. Whole days:
     * `transaction_date` is a date, and the server's UTC date is a day off for
     * American users every evening and for Asian ones every morning.
     */
    private function lastThirtyDays(User $user): PeriodComparator
    {
        $today = $user->localToday();

        return new PeriodComparator($today->copy()->subDays(29), $today);
    }
}
