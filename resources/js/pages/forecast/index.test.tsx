import { accountMonths, withLine } from '@/lib/forecast/edits';
import { type ProjectionInput } from '@/lib/forecast/types';
import {
    type ForecastAllData,
    type ForecastData,
    type ForecastReviewPrompt,
    type ForecastSimulation,
} from '@/types/forecast';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
    allForecast,
    allTotal,
    forecast,
    home,
    line,
    MONTHS,
    projected,
} from './forecast.fixture';
import ForecastPage from './index';

const { visit, reload, post, viewport } = vi.hoisted(() => ({
    visit: vi.fn(),
    reload: vi.fn(),
    post: vi.fn(),
    viewport: { isMobile: false },
}));

vi.mock('@inertiajs/react', async () => ({
    Head: () => null,
    Link: (await import('@/lib/inertia-link.fixture')).FixtureLink,
    router: { visit, reload, post },
    usePage: () => ({
        props: {
            pricing: { defaultPlan: 'monthly' },
            categories: [
                {
                    id: 'home',
                    name: 'Home',
                    icon: 'House',
                    color: 'blue',
                    type: 'expense',
                    cashflow_direction: 'out',
                    parent_id: null,
                },
            ],
        },
    }),
}));

vi.mock('@/hooks/use-mobile', () => ({
    useIsMobile: () => viewport.isMobile,
}));

vi.mock('@/layouts/app/app-sidebar-layout', () => ({
    default: ({ children }: { children: ReactNode }) => <div>{children}</div>,
}));

vi.mock('@/components/subscription/upgrade-dialog', () => ({
    UpgradeDialog: ({ open }: { open: boolean }) =>
        open ? <div data-test="upgrade-dialog" /> : null,
}));

vi.mock('@/components/ui/amount-display', () => ({
    AmountDisplay: ({ amountInCents }: { amountInCents: number }) => (
        <span>{amountInCents}</span>
    ),
}));

vi.mock('@/hooks/use-format-amount', () => ({
    useFormatAmount: () => ({
        formatAmount: (amount: number) => `€${amount / 100}`,
        formatAmountNumber: (amount: number) => String(amount / 100),
        formatCompactAmount: (amount: number) => `€${amount / 100000}k`,
    }),
}));

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en' }));

/** Opens the desktop account filter, as a pointer press on it does. */
function openAccountMenu(): void {
    fireEvent.pointerDown(
        document.querySelector('[data-test="forecast-account-filter"]')!,
        { button: 0, ctrlKey: false },
    );
}

function renderPage(
    data: ForecastData | ForecastAllData,
    projectionInput: ProjectionInput | null = null,
    reviewPrompt: ForecastReviewPrompt = { hasLines: true, reviewed: false },
    newSuggestionCount: number | undefined = 0,
) {
    return render(
        <ForecastPage
            forecast={data}
            projectionInput={projectionInput}
            simulation={null}
            reviewPrompt={reviewPrompt}
            newSuggestionCount={newSuggestionCount}
        />,
    );
}

function selectedColumn(): string | null {
    return (
        document
            .querySelector('[data-test^="forecast-column-"][data-selected]')
            ?.getAttribute('data-test')
            ?.replace('forecast-column-', '') ?? null
    );
}

describe('the forecast page with no account in it', () => {
    it('lists the excluded accounts so one can be switched on', () => {
        visit.mockClear();
        render(
            <ForecastPage
                forecast={{
                    scope: 'account',
                    today: '2026-11-26',
                    horizon: 6,
                    isPro: true,
                    account: null,
                    accounts: [],
                    accountChoices: [
                        {
                            id: 'house',
                            name: 'House',
                            type: 'real_estate',
                            included: false,
                            projectionOnly: true,
                        },
                    ],
                }}
                projectionInput={null}
                simulation={null}
                reviewPrompt={{ hasLines: false, reviewed: false }}
            />,
        );

        const house = document.querySelector(
            '[data-test="forecast-account-choice-house"]',
        ) as HTMLElement;
        expect(house).toHaveTextContent('Not in the forecast');

        fireEvent.click(within(house).getByRole('checkbox'));
        expect(visit.mock.calls.at(-1)?.[0]).toBe('/forecast/accounts/house');
    });
});

describe('the forecast page', () => {
    it('heads the plan above its card, with "Expand all" next to the heading', () => {
        renderPage(forecast());

        const card = document.querySelector('[data-test="forecast-plan"]')!;
        const heading = screen.getByRole('heading', { name: 'Your plan' });

        expect(card.contains(heading)).toBe(false);
        expect(
            card.contains(
                document.querySelector('[data-test="forecast-toggle-all"]'),
            ),
        ).toBe(false);
        expect(heading.closest('section')?.contains(card)).toBe(true);
    });

    it('opens the group that explains the problem and folds the rest on demand', () => {
        renderPage(forecast());

        expect(
            screen.getByText('Car insurance', { selector: 'span' }),
        ).toBeInTheDocument();

        fireEvent.click(screen.getByRole('button', { name: /Home/ }));
        expect(screen.queryByText('Estimate')).not.toBeInTheDocument();

        fireEvent.click(
            document.querySelector('[data-test="forecast-toggle-all"]')!,
        );
        expect(screen.getByText('Estimate')).toBeInTheDocument();
        expect(screen.getByText('Collapse all')).toBeInTheDocument();

        fireEvent.click(screen.getByText('Collapse all'));
        expect(screen.queryByText('Estimate')).not.toBeInTheDocument();
        expect(screen.getByText('Expand all')).toBeInTheDocument();
    });

    it('selects the problem month first and follows the month picked on the chart', () => {
        renderPage(forecast());

        expect(selectedColumn()).toBe('2027-04');

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-chart-month-2027-01"]',
            )!,
        );
        expect(selectedColumn()).toBe('2027-01');

        const alert = document.querySelector<HTMLElement>(
            '[data-test="forecast-alert-strong"]',
        )!;
        fireEvent.click(
            within(alert).getByRole('button', {
                name: 'See April 2027 in the plan',
            }),
        );
        expect(selectedColumn()).toBe('2027-04');
    });

    it('moves to the problem month of fresh figures, unless the user picked one', () => {
        const withProblemIn = (month: string) => (
            <ForecastPage
                forecast={forecast({
                    alert: { ...forecast().alert, month },
                })}
                projectionInput={null}
                simulation={null}
                reviewPrompt={{ hasLines: true, reviewed: false }}
            />
        );
        const { rerender } = render(withProblemIn('2027-02'));
        expect(selectedColumn()).toBe('2027-02');

        // A stored copy whose fresh page lands without a remount.
        rerender(withProblemIn('2027-04'));
        expect(selectedColumn()).toBe('2027-04');
        expect(screen.getByText('Car insurance')).toBeInTheDocument();

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-chart-month-2027-01"]',
            )!,
        );
        rerender(withProblemIn('2027-03'));
        expect(selectedColumn()).toBe('2027-01');
    });

    it('cannot pick a past month', () => {
        renderPage(forecast());

        const past = document.querySelector<HTMLButtonElement>(
            '[data-test="forecast-chart-month-2026-09"]',
        )!;

        expect(past).toBeDisabled();
    });

    it('shows the current month against the plan', () => {
        renderPage(forecast());

        // Home is already open: its yearly insurance explains April.
        expect(screen.getByText('✓ as planned')).toBeInTheDocument();
        expect(screen.getByText('of 60 · 40 left')).toBeInTheDocument();
    });

    it('shows what an income estimate already received this month as money in', () => {
        renderPage(
            forecast({
                plan: {
                    income: [
                        {
                            ...home,
                            key: 'work',
                            section: 'income',
                            categoryId: 'work',
                            name: 'Work',
                            items: [],
                            estimate: {
                                ...home.estimate!,
                                kind: 'income',
                                amounts: { '2026-12': 300000 },
                                current: {
                                    spent: 100000,
                                    planned: 300000,
                                    left: 200000,
                                },
                            },
                        },
                    ],
                    expenses: [home],
                    transfers: [],
                },
            }),
        );

        // A category with nothing added to it is one row: no toggle.
        expect(
            screen.queryByRole('button', { name: /^Work/ }),
        ).not.toBeInTheDocument();

        const cell = screen.getByText('of 3000 · 2000 left').parentElement!;

        expect(cell).toHaveTextContent('+1000');
        expect(cell).toHaveClass('text-success');
        expect(cell).not.toHaveTextContent('-1000');
    });

    it('tells a line still to come from one that is overdue', () => {
        const pending = (id: string, date: string) =>
            line({
                id,
                name: id,
                current: { planned: -100, real: null, date, status: 'pending' },
            });
        renderPage(
            forecast({
                plan: {
                    income: [],
                    expenses: [
                        {
                            ...home,
                            items: [
                                pending('Gym', '2026-11-02'),
                                pending('Phone', '2026-11-28'),
                            ],
                        },
                    ],
                    transfers: [],
                },
                alert: {
                    level: 'ok',
                    month: null,
                    min: null,
                    minDate: null,
                    softMonths: [],
                    causes: [],
                    transfer: null,
                },
            }),
        );
        fireEvent.click(
            document.querySelector('[data-test="forecast-toggle-all"]')!,
        );

        expect(screen.getByText('expected on the 2')).toBeInTheDocument();
        expect(screen.getByText('arrives on the 28')).toBeInTheDocument();
    });

    it('warns against the minimum the user set, drawn on the chart', () => {
        const base = forecast();
        renderPage(
            forecast({
                account: { ...base.account, alertThreshold: 1000000 },
            }),
        );

        expect(
            document.querySelector('[data-test="forecast-alert-strong"]'),
        ).toHaveTextContent(
            'Around Apr 10, 2027 you could go below your €10000 minimum',
        );
        expect(
            document.querySelector('[data-test="forecast-chart"]'),
        ).toHaveTextContent('Your minimum (€10000)');
    });

    it('adds to the plan from the page header, not the chart', () => {
        renderPage(forecast());

        const add = screen.getByRole('button', { name: 'Add to the plan' });
        expect(add).toHaveAttribute('data-variant', 'outline');
        expect(
            within(
                document.querySelector<HTMLElement>(
                    '[data-test="forecast-chart"]',
                )!,
            ).queryByRole('button', { name: 'Add to the plan' }),
        ).not.toBeInTheDocument();
    });

    it('marks the account with a problem and says it in a strong alert', () => {
        renderPage(forecast());

        expect(
            within(
                document.querySelector(
                    '[data-test="forecast-account-filter"]',
                )!,
            ).getByRole('img', { name: 'has a warning' }),
        ).toBeInTheDocument();
        expect(
            document.querySelector('[data-test="forecast-alert-strong"]'),
        ).toHaveTextContent('Around Apr 10, 2027 you could go below zero');
        expect(
            document.querySelector('[data-test="forecast-alert-strong"]'),
        ).toHaveTextContent('Most likely low: €-500.');
        expect(
            document.querySelector('[data-test="forecast-free-banner"]'),
        ).toBeNull();
    });

    it('says the trend an account with only a balance history is projected along', () => {
        const trend = { monthly: 29986, band: 3023, points: 12 };
        const base = forecast();
        renderPage(
            forecast({
                account: { ...base.account, trend },
                accounts: [base.accounts[0], { ...base.accounts[1], trend }],
            }),
        );

        expect(
            document.querySelector('[data-test="forecast-trend"]'),
        ).toHaveTextContent('Trend of the last 12 months: +€299.86/month');
        openAccountMenu();
        expect(
            document.querySelector('[data-test="forecast-tab-savings"]'),
        ).toHaveTextContent('trend +€299.86/month');
    });

    it('says an account without enough history is kept flat', () => {
        const base = forecast();
        renderPage(
            forecast({
                account: {
                    ...base.account,
                    trend: { monthly: null, band: null, points: 3 },
                },
            }),
        );

        expect(
            document.querySelector('[data-test="forecast-trend"]'),
        ).toHaveTextContent('Not enough history: kept flat');
    });

    it('says the account holds up when nothing is wrong', () => {
        renderPage(
            forecast({
                alert: {
                    level: 'ok',
                    month: null,
                    min: null,
                    minDate: null,
                    softMonths: [],
                    causes: [],
                    transfer: null,
                },
            }),
        );

        expect(
            document.querySelector('[data-test="forecast-alert-ok"]'),
        ).toHaveTextContent('Your Checking holds up for the next 6 months');
    });
});

describe('the forecast page without Pro', () => {
    const locked = forecast({
        isPro: false,
        lockedAlertCount: 1,
        months: [
            { month: '2026-11', status: 'current' },
            { month: '2026-12', status: 'future' },
            ...MONTHS.slice(2).map((month) => ({
                month,
                status: 'locked' as const,
            })),
        ],
        projection: MONTHS.slice(0, 2).map((month) => projected(month, 110000)),
        alert: {
            level: 'ok',
            month: null,
            min: null,
            minDate: null,
            softMonths: [],
            causes: [],
            transfer: null,
        },
        plan: {
            income: [],
            expenses: [
                {
                    ...home,
                    items: [
                        line({
                            amounts: { '2026-11': -190000, '2026-12': -190000 },
                        }),
                    ],
                    estimate: {
                        ...home.estimate!,
                        amounts: { '2026-12': -6000 },
                    },
                },
            ],
            transfers: [],
        },
    });

    it('blurs the locked months, tags them PRO and offers the upgrade', () => {
        renderPage(locked);
        fireEvent.click(
            document.querySelector('[data-test="forecast-toggle-all"]')!,
        );

        const columns = MONTHS.slice(2).map((month) =>
            document.querySelector(`[data-test="forecast-column-${month}"]`),
        );
        columns.forEach((column) => expect(column).toHaveTextContent('PRO'));
        expect(
            document.querySelectorAll('[data-test="forecast-locked-cell"]')
                .length,
        ).toBeGreaterThan(0);
        expect(screen.getAllByText('Pro').length).toBe(4);
        expect(
            document.querySelector('[data-test="forecast-alert-ok"]'),
        ).toBeNull();

        const banner = document.querySelector(
            '[data-test="forecast-free-banner"]',
        )!;
        expect(banner).toHaveTextContent('You have 1 warning further ahead');

        fireEvent.click(
            within(banner as HTMLElement).getByRole('button', {
                name: 'Unlock 12 months with Pro',
            }),
        );
        expect(
            document.querySelector('[data-test="upgrade-dialog"]'),
        ).not.toBeNull();
    });

    it('does not let a locked month be picked', () => {
        renderPage(locked);

        expect(
            document.querySelector(
                '[data-test="forecast-chart-month-2027-03"]',
            ),
        ).toBeDisabled();
    });
});

describe('editing the forecast', () => {
    /** The engine's input for the fixture: rent, salary and a yearly insurance on checking. */
    function editingInput(): ProjectionInput {
        const base: ProjectionInput = {
            accounts: [
                { id: 'checking', openingBalance: 100000 },
                { id: 'savings', openingBalance: 900000 },
            ],
            occurrences: [],
            estimates: [],
            startDate: '2026-11-26',
            horizonMonths: 7,
        };
        const rent = forecast().plan.expenses[0].items[0].definition;

        return withLine(
            withLine(withLine(base, 'rent', [rent]), 'salary', [
                {
                    ...rent,
                    id: 'salary',
                    anchorDate: '2026-01-01',
                    versions: [{ effectiveFrom: '2026-01-01', amount: 300000 }],
                },
            ]),
            'insurance',
            [
                {
                    ...rent,
                    id: 'insurance',
                    frequency: 'yearly',
                    anchorDate: '2027-04-03',
                    versions: [
                        { effectiveFrom: '2027-04-03', amount: -705000 },
                    ],
                },
            ],
        );
    }

    function editable(overrides: Partial<ForecastData> = {}): ForecastData {
        const base = forecast(overrides);
        const [rent, insurance] = base.plan.expenses[0].items;

        return {
            ...base,
            projection: accountMonths(editingInput(), 'checking'),
            plan: {
                ...base.plan,
                expenses: [
                    {
                        ...base.plan.expenses[0],
                        items: [
                            {
                                ...rent,
                                occurrenceDates: Object.fromEntries(
                                    [...MONTHS, '2027-05'].map((month) => [
                                        month,
                                        `${month}-05`,
                                    ]),
                                ),
                            },
                            {
                                ...insurance,
                                definition: {
                                    ...insurance.definition,
                                    id: 'insurance',
                                    frequency: 'yearly',
                                    anchorDate: '2027-04-03',
                                },
                                occurrenceDates: { '2027-04': '2027-04-03' },
                            },
                        ],
                    },
                ],
            },
        };
    }

    function lastVisit() {
        return visit.mock.calls.at(-1) as [
            string,
            {
                method: string;
                data: Record<string, unknown>;
                only: string[];
                optimistic: (props: unknown) => {
                    forecast: ForecastData;
                    projectionInput: ProjectionInput;
                };
            },
        ];
    }

    function sheet(test: string): HTMLElement {
        return document.querySelector(`[data-test="${test}"]`) as HTMLElement;
    }

    it('opens the line of a month, shows what the change does and saves it optimistically', () => {
        visit.mockClear();
        const data = editable();
        renderPage(data, editingInput());

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-cell-line:rent-2027-03"]',
            )!,
        );

        const edit = sheet('forecast-line-sheet');
        expect(edit).toHaveTextContent('Rent · March 2027');
        expect(edit).toHaveTextContent('Before: €1900');
        expect(edit).toHaveTextContent('March 2027 onwards');

        fireEvent.change(within(edit).getByLabelText('Amount'), {
            target: { value: '2000' },
        });
        expect(within(edit).getByRole('status')).toHaveTextContent(
            'With this change, the minimum of April 2027 drops from €-550 to €-750.',
        );

        fireEvent.click(within(edit).getByRole('button', { name: 'Save' }));

        const [url, options] = lastVisit();
        expect(url).toBe('/forecast/items/rent');
        expect(options.method).toBe('patch');
        expect(options.only).toEqual([
            'forecast',
            'projectionInput',
            'simulation',
        ]);
        expect(options.data).toMatchObject({
            scope: 'from_here',
            occurrence_date: '2027-03-05',
            amount: 200000,
        });

        const optimistic = options.optimistic({
            forecast: data,
            projectionInput: editingInput(),
        });
        expect(optimistic.forecast.alert).toMatchObject({
            level: 'strong',
            month: '2027-04',
            min: -75000,
        });
        expect(
            optimistic.forecast.plan.expenses[0].items[0].amounts,
        ).toMatchObject({ '2027-02': -190000, '2027-03': -200000 });
    });

    it('shows a change to a line in the forecast first, without saving it', () => {
        visit.mockClear();
        renderPage(editable(), editingInput());

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-cell-line:rent-2027-03"]',
            )!,
        );
        const edit = sheet('forecast-line-sheet');
        fireEvent.change(within(edit).getByLabelText('Amount'), {
            target: { value: '2000' },
        });
        fireEvent.click(
            within(edit).getByRole('button', {
                name: 'See it first in the forecast',
            }),
        );

        const [url, options] = lastVisit();
        expect(url).toBe('/forecast/simulation/items/rent');
        expect(options.method).toBe('post');
        expect(options.data).toMatchObject({
            scope: 'from_here',
            occurrence_date: '2027-03-05',
            amount: 200000,
        });
    });

    it('opens a line tapped on the phone as a full-height bottom sheet', () => {
        viewport.isMobile = true;

        try {
            renderPage(editable(), editingInput());

            fireEvent.click(
                document.querySelector(
                    '[data-test="forecast-entry-line:insurance"]',
                )!,
            );

            const edit = sheet('forecast-line-sheet');
            expect(edit).toHaveTextContent('Car insurance · April 2027');
            expect(edit.className).toContain('h-[calc(100dvh');
            expect(edit.className).toContain('bottom-0');
        } finally {
            viewport.isMobile = false;
        }
    });

    it('marks a simulated line on the phone and does not open it', () => {
        viewport.isMobile = true;

        try {
            const data = editable();
            data.plan.expenses[0].items[1].simulated = true;
            renderPage(data, editingInput());

            const entry = document.querySelector(
                '[data-test="forecast-entry-line:insurance"]',
            ) as HTMLElement;
            expect(
                entry.querySelector('[data-test="forecast-simulated-line"]'),
            ).toHaveTextContent('Simulation');

            fireEvent.click(entry);
            expect(sheet('forecast-line-sheet')).toBeNull();
        } finally {
            viewport.isMobile = false;
        }
    });

    it('stops forecasting a line', () => {
        visit.mockClear();
        renderPage(editable(), editingInput());

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-cell-line:insurance-2027-04"]',
            )!,
        );
        fireEvent.click(
            within(sheet('forecast-line-sheet')).getByRole('button', {
                name: 'Stop forecasting it',
            }),
        );
        expect(visit).not.toHaveBeenCalled();
        fireEvent.click(
            within(screen.getByRole('alertdialog')).getByRole('button', {
                name: 'Stop forecasting it',
            }),
        );

        const [url, options] = lastVisit();
        expect(url).toBe('/forecast/items/insurance');
        expect(options.method).toBe('delete');
        expect(
            options.optimistic({
                forecast: editable(),
                projectionInput: editingInput(),
            }).forecast.alert.level,
        ).toBe('ok');
    });

    it('opens the suggested transfer from the warning, prefilled, with before and after', () => {
        visit.mockClear();
        const transfer = {
            fromAccountId: 'savings',
            amount: 60000,
            date: '2027-04-01',
            month: '2027-04',
        };
        const data = editable();
        renderPage(
            { ...data, alert: { ...data.alert, transfer } },
            editingInput(),
        );

        expect(
            document.querySelector(
                '[data-test="forecast-cell-suggestion:transfer-2027-04"]',
            ),
        ).toHaveTextContent('+600?');

        fireEvent.click(
            screen.getByRole('button', {
                name: 'Plan a transfer of €600 from Savings',
            }),
        );

        const add = sheet('forecast-add-sheet');
        expect(
            within(add).getByRole('radio', { name: 'Transfer' }),
        ).toHaveAttribute('aria-checked', 'true');
        expect(sheet('forecast-before-after')).toHaveTextContent(
            'This is how April looks',
        );
        expect(sheet('forecast-before-after')).toHaveTextContent(
            'Checking · min.€-550→€50',
        );
        expect(sheet('forecast-before-after')).toHaveTextContent(
            'Total of your accounts',
        );

        fireEvent.click(
            within(add).getByRole('button', { name: 'Add transfer' }),
        );

        const [url, options] = lastVisit();
        expect(url).toBe('/forecast/items');
        expect(options.method).toBe('post');
        expect(options.data).toMatchObject({
            type: 'transfer',
            account_id: 'savings',
            destination_account_id: 'checking',
            destination_external: false,
            amount: 60000,
            date: '2027-04-01',
            frequency: 'once',
        });
    });

    it('only opens the months that can still change', () => {
        renderPage(editable(), editingInput());

        expect(
            document.querySelector(
                '[data-test="forecast-cell-line:rent-2026-11"]',
            ),
        ).toBeNull();
        expect(
            document.querySelector(
                '[data-test="forecast-cell-line:insurance-2027-03"]',
            ),
        ).toBeNull();
    });

    it('opens nothing without the projection input', () => {
        renderPage(editable());

        expect(
            document.querySelector('[data-test^="forecast-cell-"]'),
        ).toBeNull();
        expect(
            document.querySelector('[data-test="forecast-add"]'),
        ).toBeDisabled();
    });

    it('adds a line from the header, adjusts a category and changes the wanted minimum', () => {
        visit.mockClear();
        renderPage(editable(), editingInput());

        expect(
            screen.queryByText(/Add something concrete/),
        ).not.toBeInTheDocument();
        fireEvent.click(document.querySelector('[data-test="forecast-add"]')!);
        expect(sheet('forecast-add-sheet')).toHaveTextContent(
            "What repeats every month is already in its category's estimate",
        );
        fireEvent.click(
            within(sheet('forecast-add-sheet')).getByRole('button', {
                name: 'Cancel',
            }),
        );

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-cell-group:expenses:home-2027-01"]',
            )!,
        );
        const estimate = sheet('forecast-estimate-sheet');
        expect(estimate).toHaveTextContent('Home · January 2027');
        expect(estimate).toHaveTextContent('Now: €60, likely ± €24');
        fireEvent.change(
            within(estimate).getByLabelText('What you expect to spend'),
            {
                target: { value: '100' },
            },
        );
        fireEvent.click(within(estimate).getByRole('button', { name: 'Save' }));
        expect(lastVisit()[1].data).toEqual({
            account_id: 'checking',
            category_id: 'home',
            kind: 'expense',
            month: '2027-01',
            amount: 10000,
            scope: 'from_here',
        });

        fireEvent.click(
            document.querySelector('[data-test="forecast-change-minimum"]')!,
        );
        expect(sheet('forecast-account-sheet')).toHaveTextContent(
            'Wanted minimum',
        );
    });

    it('adjusts "Other income" on the income side, and shows it at once', () => {
        visit.mockClear();
        const otherIncome = {
            ...home,
            key: 'other',
            section: 'income' as const,
            categoryId: null,
            name: null,
            items: [],
            estimate: {
                kind: 'income' as const,
                basis: 'median' as const,
                budgetAmount: null,
                amounts: { '2027-01': 20000, '2027-02': 20000 },
                current: null,
            },
        };
        const input: ProjectionInput = {
            ...editingInput(),
            estimates: ['2027-01', '2027-02'].map((month) => ({
                accountId: 'checking',
                categoryId: null,
                kind: 'income',
                month,
                amount: 20000,
                day: 15,
            })),
        };
        renderPage(
            editable({
                plan: {
                    income: [otherIncome],
                    expenses: [home],
                    transfers: [],
                },
            }),
            input,
        );

        const cell = document.querySelector<HTMLElement>(
            '[data-test="forecast-cell-group:income:other-2027-01"]',
        )!;
        expect(cell).toHaveTextContent('≈ +200');
        expect(cell.firstElementChild).toHaveAttribute(
            'title',
            'Can vary by 20',
        );

        fireEvent.click(cell);
        const estimate = sheet('forecast-estimate-sheet');
        expect(estimate).toHaveTextContent('Other income · January 2027');
        fireEvent.change(
            within(estimate).getByLabelText('What you expect to receive'),
            { target: { value: '500' } },
        );
        fireEvent.click(within(estimate).getByRole('button', { name: 'Save' }));

        const [, options] = lastVisit();
        expect(options.data).toEqual({
            account_id: 'checking',
            category_id: null,
            kind: 'income',
            month: '2027-01',
            amount: 50000,
            scope: 'from_here',
        });

        const { forecast: optimistic, projectionInput } = options.optimistic({
            forecast: editable(),
            projectionInput: input,
        });
        // From January on: every month shown after it takes the new figure.
        expect(optimistic.plan.income[0].estimate?.amounts).toEqual({
            '2027-01': 50000,
            '2027-02': 50000,
            '2027-03': 50000,
            '2027-04': 50000,
            '2027-05': 50000,
        });
        expect(
            projectionInput.estimates?.find(
                (candidate) => candidate.month === '2027-01',
            ),
        ).toMatchObject({ kind: 'income', categoryId: null, amount: 50000 });
    });

    it('lists every account, an excluded house can be switched on, and a projection-only one never asks for a minimum', () => {
        visit.mockClear();
        const data = editable({
            accountChoices: [
                ...forecast().accountChoices,
                {
                    id: 'broker',
                    name: 'Broker',
                    type: 'investment',
                    included: true,
                    projectionOnly: true,
                },
                {
                    id: 'house',
                    name: 'House',
                    type: 'real_estate',
                    included: false,
                    projectionOnly: true,
                },
            ],
        });
        renderPage(data, editingInput());

        openAccountMenu();
        fireEvent.click(
            document.querySelector('[data-test="forecast-choose-accounts"]')!,
        );

        const accounts = sheet('forecast-accounts-sheet');
        expect(
            accounts.querySelector(
                '[data-test="forecast-account-choice-broker"]',
            ),
        ).toHaveTextContent(
            'Projection only: counts toward the total, never warns',
        );

        const house = accounts.querySelector(
            '[data-test="forecast-account-choice-house"]',
        ) as HTMLElement;
        expect(house).toHaveTextContent('Not in the forecast');

        fireEvent.click(within(house).getByRole('checkbox'));
        const [url, options] = lastVisit();
        expect(url).toBe('/forecast/accounts/house');
        expect(options.method).toBe('patch');
        expect(options.data).toEqual({ included: true });
    });

    it('says a projection-only account never warns instead of asking for its minimum', () => {
        const base = forecast();
        renderPage(
            editable({
                account: {
                    ...base.account,
                    type: 'investment',
                    projectionOnly: true,
                    alertThreshold: null,
                },
            }),
            editingInput(),
        );

        expect(
            document.querySelector('[data-test="forecast-kpis"]') ??
                document.body,
        ).toHaveTextContent('Projection only, never warns');

        fireEvent.click(
            document.querySelector('[data-test="forecast-change-minimum"]')!,
        );
        const settings = sheet('forecast-account-sheet');
        expect(settings).not.toHaveTextContent('Wanted minimum');
        expect(
            settings.querySelector(
                '[data-test="forecast-account-never-warns"]',
            ),
        ).not.toBeNull();

        fireEvent.click(
            settings.querySelector(
                '[data-test="forecast-account-choose-accounts"]',
            )!,
        );
        expect(sheet('forecast-accounts-sheet')).not.toBeNull();
    });

    it('shows a usual transfer between accounts as a read-only row', () => {
        const usual = line({
            id: 'usual-transfer',
            name: 'Savings',
            kind: 'transfer',
            source: 'estimate',
            direction: 'out',
            counterpartyName: 'Savings',
            amounts: { '2026-12': -50000, '2027-01': -50000 },
            occurrenceDates: {},
            current: { planned: null, real: null, date: null, status: 'none' },
        });
        renderPage(
            editable({
                plan: { income: [], expenses: [home], transfers: [usual] },
            }),
            editingInput(),
        );

        const row = document.querySelector<HTMLElement>(
            '[data-test="forecast-row-line:usual-transfer"]',
        )!;
        expect(row).toHaveTextContent('→ Savings');
        expect(row).toHaveTextContent('-500');
        expect(row.querySelector('[data-test^="forecast-cell-"]')).toBeNull();
    });
});

describe('the review on the forecast page', () => {
    beforeEach(() => {
        reload.mockClear();
        window.localStorage.clear();
    });

    it('invites a user with no line yet to the review instead of opening it', () => {
        renderPage(forecast(), null, { hasLines: false, reviewed: false }, 3);

        expect(
            document.querySelector('[data-test="forecast-review"]'),
        ).toBeNull();
        expect(
            document.querySelector('[data-test="forecast-no-lines"]'),
        ).toHaveTextContent(
            'Your forecast is an estimate from your last 3 months',
        );

        fireEvent.click(
            screen.getByRole('button', { name: 'Review in 2 minutes' }),
        );
        expect(
            document.querySelector('[data-test="forecast-review"]'),
        ).not.toBeNull();
        expect(reload).toHaveBeenCalledWith({ only: ['review'] });
    });

    it('neither opens nor asks for it again once it was answered', () => {
        renderPage(forecast(), null, { hasLines: false, reviewed: true }, 2);

        expect(
            document.querySelector('[data-test="forecast-review"]'),
        ).toBeNull();
        expect(
            document.querySelector('[data-test="forecast-no-lines"]'),
        ).toBeNull();
        expect(
            document.querySelector('[data-test="forecast-review-link"]'),
        ).toHaveTextContent('Yearly payments found (2 new)');
    });

    it('hides the invitation for good once dismissed', () => {
        const { unmount } = renderPage(
            forecast(),
            null,
            { hasLines: false, reviewed: false },
            3,
        );

        fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
        expect(
            document.querySelector('[data-test="forecast-no-lines"]'),
        ).toBeNull();
        expect(
            window.localStorage.getItem('forecast-review-skipped:guest'),
        ).toBe('1');

        unmount();
        renderPage(forecast(), null, { hasLines: false, reviewed: false }, 3);
        expect(
            document.querySelector('[data-test="forecast-no-lines"]'),
        ).toBeNull();
    });

    it('links the new suggestions from the plan once there are lines', () => {
        renderPage(forecast(), null, { hasLines: true, reviewed: false }, 2);

        expect(
            document.querySelector('[data-test="forecast-review"]'),
        ).toBeNull();
        expect(
            document.querySelector('[data-test="forecast-no-lines"]'),
        ).toBeNull();

        const link = document.querySelector(
            '[data-test="forecast-review-link"]',
        )!;
        expect(link).toHaveTextContent('Yearly payments found (2 new)');

        fireEvent.click(link);
        expect(
            document.querySelector('[data-test="forecast-review"]'),
        ).not.toBeNull();
    });

    it('starts the forecast over after asking, and opens the review again', async () => {
        window.localStorage.setItem('forecast-review-skipped:guest', '1');
        post.mockClear();
        renderPage(forecast(), null, { hasLines: true, reviewed: false }, 0);

        fireEvent.pointerDown(screen.getByLabelText('More options'), {
            button: 0,
            ctrlKey: false,
        });
        fireEvent.click(
            within(await screen.findByRole('menu')).getByText('Start over'),
        );

        expect(
            screen.getByRole('alertdialog', {
                name: 'Start your forecast over?',
            }),
        ).toHaveTextContent(
            'Your edits, yearly payments, account settings and alerts',
        );
        expect(post).not.toHaveBeenCalled();

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-start-over-confirm"]',
            )!,
        );

        expect(post).toHaveBeenCalledWith(
            '/forecast/start-over',
            {},
            expect.anything(),
        );

        act(() => post.mock.calls[0][2].onSuccess());

        expect(screen.queryByRole('alertdialog')).toBeNull();
        expect(
            window.localStorage.getItem('forecast-review-skipped:guest'),
        ).toBeNull();
        expect(
            document.querySelector('[data-test="forecast-review"]'),
        ).not.toBeNull();
    });

    it('has no link when nothing new was found', () => {
        renderPage(forecast(), null, { hasLines: true, reviewed: false }, 0);

        expect(
            document.querySelector('[data-test="forecast-review-link"]'),
        ).toBeNull();
    });
});

describe('the "All accounts" view', () => {
    const total = allTotal;
    const all = allForecast;

    function row(id: string): HTMLElement {
        return document.querySelector(
            `[data-test="forecast-row-${id}"]`,
        ) as HTMLElement;
    }

    it('opens "Available money" with the projection-only accounts left out and said why', () => {
        const base = all();
        renderPage(
            all({
                scope: 'mine',
                accounts: [
                    ...base.accounts,
                    {
                        id: 'broker',
                        name: '401(k)',
                        type: 'retirement',
                        currencyCode: 'EUR',
                        projectionOnly: true,
                        trend: null,
                        hasAlert: false,
                    },
                ],
            }),
        );

        expect(
            document.querySelector('[data-test="forecast-account-filter"]'),
        ).toHaveTextContent('Available money · Checking, Savings');
        expect(
            document.querySelector(
                '[data-test="forecast-projection-only-note"]',
            ),
        ).toHaveTextContent(
            '401(k) is projection-only and not counted as money you can spend.',
        );
        expect(
            screen.getByText('Your plan · available money'),
        ).toBeInTheDocument();
        expect(
            screen.queryByText('Your plan · all accounts'),
        ).not.toBeInTheDocument();
        expect(
            screen.getByText(/Your categories adding up your available money/),
        ).toBeInTheDocument();
        expect(
            screen.getByText(
                'your main categories, adding up your available money',
            ),
        ).toBeInTheDocument();
    });

    it('says nothing about projection-only accounts on "All accounts"', () => {
        renderPage(all());

        expect(
            screen.getByText('Your plan · all accounts'),
        ).toBeInTheDocument();

        expect(
            document.querySelector(
                '[data-test="forecast-projection-only-note"]',
            ),
        ).toBeNull();
    });

    it('selects "All accounts" in the filter and says the money is in the wrong account', () => {
        renderPage(all());

        expect(
            document.querySelector('[data-test="forecast-account-filter"]'),
        ).toHaveTextContent('All accounts1 warning');

        const alert = document.querySelector(
            '[data-test="forecast-all-alert-split"]',
        )!;
        expect(alert).toHaveTextContent(
            'Together you are doing fine, but the money is not where you need it',
        );
        expect(alert).toHaveTextContent(
            'Your total holds in April 2027, but Checking drops to €-500. You have enough in Savings to cover it with a transfer.',
        );
        expect(
            within(alert as HTMLElement).getByRole('link', {
                name: 'See Checking',
            }),
        ).toBeInTheDocument();
    });

    it('says the total itself does not hold when no account can lend', () => {
        renderPage(
            all({
                alert: { ...all().alert, level: 'short', transfer: null },
            }),
        );

        expect(
            document.querySelector('[data-test="forecast-all-alert-short"]'),
        ).toHaveTextContent('Together your accounts do not cover April');
        expect(
            document.querySelector('[data-test="forecast-all-plan-transfer"]'),
        ).toBeNull();
    });

    it('links the new suggestions to the review over the plan', () => {
        renderPage(all(), null, { hasLines: true, reviewed: false }, 2);

        const link = document.querySelector(
            '[data-test="forecast-review-link"]',
        )!;
        expect(link).toHaveTextContent('Yearly payments found (2 new)');

        fireEvent.click(link);
        expect(
            document.querySelector('[data-test="forecast-review"]'),
        ).not.toBeNull();
    });

    it('shows the four figures of the total', () => {
        renderPage(all());

        const kpis = document.querySelector('[data-test="forecast-kpis"]')!;
        expect(kpis).toHaveTextContent('Balance today · 2 accounts');
        expect(kpis).toHaveTextContent('Where the rise comes from+€5000');
        expect(kpis).toHaveTextContent('saved · +€450 from growth');
        expect(kpis).toHaveTextContent('Moved between your accounts');
        expect(kpis).toHaveTextContent(
            'It neither adds to nor takes from your total',
        );
    });

    it('marks the months an account runs short on the chart and the plan', () => {
        renderPage(all());

        expect(
            document.querySelector(
                '[data-test="forecast-chart-month-2027-04"]',
            ),
        ).toHaveTextContent('● 1 account');
        // One signal per month in the plan: the month's colour, named for a screen reader.
        expect(
            document.querySelector('[data-test="forecast-column-2027-04"]'),
        ).toHaveTextContent('1 account below its minimum');
        expect(
            document.querySelector('[data-test="forecast-column-2027-04"]'),
        ).toHaveClass('text-destructive');
        expect(
            document.querySelector('[data-test="forecast-column-2027-03"]'),
        ).not.toHaveTextContent('below its minimum');
    });

    it('sums the categories across accounts, lines saying their account', () => {
        renderPage(all());

        const group = row('group:expenses:home');
        expect(group).not.toHaveTextContent('concrete');
        expect(group).toHaveTextContent('≈ -2060');
        expect(group).toHaveTextContent('-1920');

        fireEvent.click(within(group).getByRole('button', { expanded: false }));

        expect(row('line:rent')).toHaveTextContent(
            'Checking · Added by you · day 5',
        );
        expect(row('line:cleaning')).toHaveTextContent(
            'Savings · Added by you',
        );
        expect(row('estimate:home:savings')).toHaveTextContent(
            'Savings · Based on your last 3 months',
        );
    });

    it('edits a category estimated on one account straight from its row', () => {
        visit.mockClear();
        const base = all();
        const [homeAll] = base.plan.expenses;
        renderPage(
            {
                ...base,
                plan: {
                    ...base.plan,
                    expenses: [{ ...homeAll, items: [] }],
                },
            },
            {
                accounts: [
                    { id: 'checking', openingBalance: 100000 },
                    { id: 'savings', openingBalance: 900000 },
                ],
                occurrences: [],
                estimates: [],
                startDate: '2026-11-26',
                horizonMonths: 7,
            },
        );

        const group = row('group:expenses:home');
        expect(
            within(group).queryByRole('button', { expanded: false }),
        ).not.toBeInTheDocument();
        expect(group).toHaveTextContent(
            'Savings · Based on your last 3 months',
        );
        expect(
            document.querySelector('[data-test="forecast-toggle-all"]'),
        ).not.toBeInTheDocument();

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-cell-group:expenses:home-2026-12"]',
            )!,
        );

        const sheet = document.querySelector(
            '[data-test="forecast-estimate-sheet"]',
        )!;
        expect(sheet).toHaveTextContent('Expenses · Savings');
        expect(sheet).toHaveTextContent('Home · December 2026');
    });

    it('lists the growth, the transfers neutral in the total and each account’s close', () => {
        renderPage(all());

        expect(row('growth')).toHaveTextContent('Savings · +12% a year');
        expect(row('growth')).toHaveTextContent('+90');
        expect(row('line:to-savings')).toHaveTextContent('Checking → Savings');
        expect(row('line:to-savings')).toHaveTextContent('500');
        // A transfer between the accounts counted never moves the total.
        expect(row('effect')).toBeNull();
        expect(row('account:checking')).toHaveTextContent(
            'Wanted minimum €300',
        );
        expect(row('account:checking')).toHaveTextContent('min. -500');
        expect(row('account:savings')).not.toHaveTextContent('min.');
        expect(row('total')).toHaveTextContent(
            String((total[1].close as number) / 100),
        );
    });

    it('says the trend of an account with only a balance history on its close, out of the yearly rates', () => {
        const base = all();
        renderPage(
            all({
                accountForecasts: [
                    base.accountForecasts[0],
                    {
                        ...base.accountForecasts[1],
                        annualRateBps: null,
                        trend: { monthly: -1500, band: 800, points: 6 },
                    },
                ],
            }),
        );

        expect(row('account:savings')).toHaveTextContent(
            'Trend of the last 12 months: €-15/month',
        );
        // The growth row stays for the trend, without a yearly rate to name.
        expect(row('growth')).not.toHaveTextContent('+12% a year');
    });

    it("edits a line on its own account and waits for the server's answer", () => {
        visit.mockClear();
        const input: ProjectionInput = {
            accounts: [
                { id: 'checking', openingBalance: 100000 },
                { id: 'savings', openingBalance: 900000 },
            ],
            occurrences: [],
            estimates: [],
            startDate: '2026-11-26',
            horizonMonths: 7,
        };
        renderPage(all(), input);

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-cell-line:to-savings-2026-12"]',
            )!,
        );

        const sheet = document.querySelector(
            '[data-test="forecast-line-sheet"]',
        )!;
        expect(sheet).toHaveTextContent('Transfer · Checking');
    });

    it('opens the suggested transfer from the warning', () => {
        renderPage(all(), {
            accounts: [
                { id: 'checking', openingBalance: 100000 },
                { id: 'savings', openingBalance: 900000 },
            ],
            occurrences: [],
            estimates: [],
            startDate: '2026-11-26',
            horizonMonths: 7,
        });

        fireEvent.click(
            document.querySelector('[data-test="forecast-all-plan-transfer"]')!,
        );

        expect(
            document.querySelector('[data-test="forecast-add-sheet"]'),
        ).not.toBeNull();
    });

    it('locks the months the free plan hides', () => {
        const visible = MONTHS.slice(0, 2);
        renderPage(
            all({
                isPro: false,
                lockedAlertCount: 1,
                alert: { ...all().alert, level: 'ok', accountId: null },
                months: MONTHS.map((month, index) => ({
                    month,
                    status:
                        index === 0
                            ? ('current' as const)
                            : index === 1
                              ? ('future' as const)
                              : ('locked' as const),
                })),
                projection: total.slice(0, 2),
                accountForecasts: all().accountForecasts.map((account) => ({
                    ...account,
                    projection: account.projection.filter((month) =>
                        visible.includes(month.month),
                    ),
                })),
            }),
        );

        expect(
            document.querySelector('[data-test="forecast-free-banner"]'),
        ).toHaveTextContent('You have 1 warning further ahead');
        expect(
            document.querySelector('[data-test="forecast-column-2027-04"]'),
        ).toHaveTextContent('PRO');
        expect(
            document.querySelectorAll('[data-test="forecast-locked-cell"]')
                .length,
        ).toBeGreaterThan(0);
        expect(
            document.querySelector('[data-test="forecast-all-alert-ok"]'),
        ).toBeNull();
    });
});

describe('the forecast page on a phone', () => {
    beforeEach(() => {
        viewport.isMobile = true;
    });

    afterEach(() => {
        viewport.isMobile = false;
    });

    function chip(month: string): HTMLElement {
        return document.querySelector(
            `[data-test="forecast-month-chip-${month}"]`,
        ) as HTMLElement;
    }

    function monthCard(): HTMLElement {
        return document.querySelector(
            '[data-test="forecast-month-card"]',
        ) as HTMLElement;
    }

    function group(id: string): HTMLElement {
        return document.querySelector(
            `[data-test="forecast-month-group-${id}"]`,
        ) as HTMLElement;
    }

    it('shows one month at a time instead of the plan table', () => {
        renderPage(forecast());

        expect(
            document.querySelector('[data-test="forecast-mobile"]'),
        ).toBeInTheDocument();
        expect(
            document.querySelector('[data-test="forecast-plan"]'),
        ).not.toBeInTheDocument();
        expect(
            screen.getByRole('button', { name: 'Add to the plan' }),
        ).toHaveAttribute('data-variant', 'outline');
        expect(
            screen.queryByText(/How you are going to be/),
        ).not.toBeInTheDocument();
        expect(screen.getByText('Balance today')).toBeInTheDocument();
        expect(
            screen.getByText('likely between €2020 and €2180'),
        ).toBeInTheDocument();
    });

    it('filters the accounts with the same menu as on a computer, which leads to choosing them', () => {
        renderPage(forecast(), {
            accounts: [{ id: 'checking', openingBalance: 100000 }],
            occurrences: [],
            estimates: [],
            startDate: '2026-11-26',
            horizonMonths: 7,
        });

        expect(
            document.querySelector('[data-test="forecast-mobile-account"]'),
        ).not.toBeInTheDocument();

        openAccountMenu();
        expect(
            document.querySelector('[data-test="forecast-account-menu"]'),
        ).toBeInTheDocument();

        fireEvent.click(
            document.querySelector('[data-test="forecast-choose-accounts"]')!,
        );
        expect(
            document.querySelector('[data-test="forecast-accounts-sheet"]'),
        ).toBeInTheDocument();
    });

    it('picks the problem month first, marks the months that run short and follows the chip or the chart', () => {
        renderPage(forecast());

        expect(chip('2027-04')).toHaveAttribute('aria-pressed', 'true');
        expect(chip('2027-04')).toHaveTextContent('⚠');
        expect(chip('2027-01')).not.toHaveTextContent('⚠');
        expect(
            within(monthCard()).getByRole('heading', { level: 2 }),
        ).toHaveTextContent('April 2027');
        expect(monthCard()).toHaveTextContent('worst case €-580');

        fireEvent.click(chip('2027-01'));
        expect(chip('2027-01')).toHaveAttribute('aria-pressed', 'true');
        expect(chip('2027-04')).toHaveAttribute('aria-pressed', 'false');
        expect(
            within(monthCard()).getByRole('heading', { level: 2 }),
        ).toHaveTextContent('January 2027');

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-mobile-bar-2027-03"]',
            )!,
        );
        expect(chip('2027-03')).toHaveAttribute('aria-pressed', 'true');

        // The last closed month only shows its tooltip: the month stays picked.
        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-mobile-bar-2026-10"]',
            )!,
        );
        expect(chip('2027-03')).toHaveAttribute('aria-pressed', 'true');
        expect(
            document.querySelector('[data-test="forecast-chart-tooltip"]'),
        ).toHaveTextContent('Actual');
    });

    it('opens a category that holds lines into them and its estimate', () => {
        renderPage(forecast());

        // April holds the yearly insurance that explains the dip: open.
        expect(group('group:expenses:home')).toHaveTextContent(
            'Rent, Car insurance',
        );
        expect(group('group:expenses:home')).toHaveTextContent('≈ -8960');
        expect(
            within(group('group:expenses:home')).getByText('Car insurance'),
        ).toBeInTheDocument();

        fireEvent.click(chip('2027-01'));
        const home = group('group:expenses:home');
        const toggle = within(home).getByRole('button', { name: /Home/ });
        expect(toggle).toHaveAttribute('aria-expanded', 'false');
        expect(
            home.querySelector('[data-test="forecast-entry-line:rent"]'),
        ).toBeNull();

        fireEvent.click(toggle);
        expect(toggle).toHaveAttribute('aria-expanded', 'true');
        expect(
            home.querySelector('[data-test="forecast-entry-line:rent"]'),
        ).toHaveTextContent('Rent');
        expect(within(home).getByText('Estimate')).toBeInTheDocument();
        expect(within(home).getByText('≈ -60')).toBeInTheDocument();
        expect(within(home).queryByText(/Add something concrete/)).toBeNull();
        expect(within(home).queryByText('Car insurance')).toBeNull();
    });

    it('says in the month in progress what was already paid, and leaves it closed to edits', () => {
        renderPage(forecast({ months: forecast().months }));

        fireEvent.click(chip('2026-11'));
        const home = group('group:expenses:home');
        fireEvent.click(within(home).getByRole('button', { name: /Home/ }));

        const rent = home.querySelector<HTMLElement>(
            '[data-test="forecast-entry-line:rent"]',
        )!;
        expect(rent).toHaveTextContent('paid');
        expect(rent.tagName).toBe('DIV');
        // What is left of the estimate: 60 planned, 20 spent.
        expect(within(home).getByText('≈ -40')).toBeInTheDocument();
    });

    it('reaches the account’s wanted minimum from today’s balance', () => {
        renderPage(forecast());

        expect(
            within(
                document.querySelector<HTMLElement>(
                    '[data-test="forecast-kpis"]',
                )!,
            ).getByText(/No wanted minimum/),
        ).toBeInTheDocument();
    });

    it('lists each income category above the expenses, and the transfers', () => {
        visit.mockClear();
        const salary = {
            ...home,
            key: 'work',
            section: 'income' as const,
            categoryId: 'work',
            name: 'Work',
            items: [],
            estimate: {
                kind: 'income' as const,
                basis: 'median' as const,
                budgetAmount: null,
                amounts: { '2027-04': 300000 },
                current: null,
            },
        };
        const otherIncome = {
            ...salary,
            key: 'other',
            categoryId: null,
            name: null,
            estimate: { ...salary.estimate, amounts: { '2027-04': 10000 } },
        };
        const toSavings = line({
            id: 'to-savings',
            name: 'To savings',
            kind: 'transfer',
            direction: 'out',
            counterpartyName: 'Savings',
            amounts: { '2027-04': -50000 },
        });
        renderPage(
            forecast({
                plan: {
                    income: [salary, otherIncome],
                    expenses: [home],
                    transfers: [toSavings],
                },
            }),
            {
                accounts: [{ id: 'checking', openingBalance: 100000 }],
                occurrences: [],
                estimates: [],
                startDate: '2026-11-26',
                horizonMonths: 7,
            },
        );

        const headings = within(monthCard())
            .getAllByRole('heading', { level: 3 })
            .map((heading) => heading.textContent);
        expect(headings).toEqual(['Income', 'Expenses', 'Transfers']);
        expect(group('group:income:work')).toHaveTextContent(
            'Based on your last 3 months',
        );
        expect(group('group:income:work')).toHaveTextContent('≈ +3000');
        expect(group('group:income:other')).toHaveTextContent('Other income');
        expect(group('transfers')).toHaveTextContent(
            '→ Savings · not spending',
        );
        expect(group('transfers')).toHaveTextContent('-500');

        fireEvent.click(
            document.querySelector(
                '[data-test="forecast-month-edit-group:income:other"]',
            )!,
        );
        const sheet = document.querySelector(
            '[data-test="forecast-estimate-sheet"]',
        )!;
        expect(sheet).toHaveTextContent('Other income · April 2027');
        expect(
            within(sheet as HTMLElement).getByLabelText(
                'What you expect to receive',
            ),
        ).toBeInTheDocument();
    });

    it('moves to another account from the menu or horizon from the select', () => {
        visit.mockClear();
        renderPage(forecast());

        expect(
            document.querySelector('[data-test="forecast-account-filter"]'),
        ).toHaveTextContent('Checking');

        openAccountMenu();
        fireEvent.click(
            document.querySelector('[data-test="forecast-tab-savings"]')!,
        );
        expect(visit.mock.calls.at(-1)?.[0]).toBe(
            '/forecast?account=savings&horizon=6',
        );

        fireEvent.change(screen.getByLabelText('Horizon'), {
            target: { value: '12' },
        });
        expect(visit.mock.calls.at(-1)?.[0]).toBe(
            '/forecast?account=checking&horizon=12',
        );
    });

    it('stacks the strong warning over one full-width button', () => {
        renderPage(forecast());

        const alert = document.querySelector<HTMLElement>(
            '[data-test="forecast-alert-strong"]',
        )!;
        expect(alert.className).toContain('flex-col');

        fireEvent.click(chip('2027-01'));
        fireEvent.click(
            within(alert).getByRole('button', {
                name: 'See April 2027 in the plan',
            }),
        );
        expect(chip('2027-04')).toHaveAttribute('aria-pressed', 'true');
    });

    it('locks the months the free plan hides and shows the upsell instead of their figures', () => {
        renderPage(
            forecast({
                isPro: false,
                lockedAlertCount: 1,
                months: [
                    { month: '2026-11', status: 'current' },
                    { month: '2026-12', status: 'future' },
                    ...MONTHS.slice(2).map((month) => ({
                        month,
                        status: 'locked' as const,
                    })),
                ],
                projection: MONTHS.slice(0, 2).map((month) =>
                    projected(month, 110000),
                ),
                alert: {
                    level: 'ok',
                    month: null,
                    min: null,
                    minDate: null,
                    softMonths: [],
                    causes: [],
                    transfer: null,
                },
            }),
        );

        expect(chip('2026-12')).toHaveAttribute('aria-pressed', 'true');
        expect(chip('2026-12')).not.toHaveAttribute('data-locked');
        expect(chip('2027-02')).toHaveAttribute('data-locked', 'true');
        expect(
            within(chip('2027-02')).getByLabelText('Available with Pro'),
        ).toBeInTheDocument();

        fireEvent.click(chip('2027-02'));
        expect(monthCard()).toBeNull();
        const locked = document.querySelector<HTMLElement>(
            '[data-test="forecast-month-locked"]',
        )!;
        expect(locked).toHaveTextContent('February 2027');
        expect(locked).not.toHaveTextContent('Rent');

        fireEvent.click(
            within(locked).getByRole('button', {
                name: 'Unlock 12 months with Pro',
            }),
        );
        expect(
            document.querySelector('[data-test="upgrade-dialog"]'),
        ).toBeInTheDocument();
    });

    it('shows the "All accounts" month with each category summed in the user\'s currency', () => {
        renderPage(allForecast());

        expect(
            document.querySelector('[data-test="forecast-account-filter"]'),
        ).toHaveTextContent('All accounts');

        fireEvent.click(chip('2026-12'));
        const home = group('group:expenses:home');
        expect(home).toHaveTextContent('≈ -2060');

        fireEvent.click(within(home).getByRole('button', { name: /Home/ }));
        expect(within(home).getByText('Cleaning')).toBeInTheDocument();
        expect(within(home).getAllByText('Savings')).toHaveLength(2);
        expect(group('transfers')).toHaveTextContent('← Checking');
    });
});

describe('simulating a line', () => {
    const input: ProjectionInput = {
        accounts: [
            { id: 'checking', openingBalance: 100000 },
            { id: 'savings', openingBalance: 900000 },
        ],
        occurrences: [],
        estimates: [],
        startDate: '2026-11-26',
        horizonMonths: 7,
    };

    const simulation: ForecastSimulation = {
        fields: {
            type: 'transfer',
            account_id: 'checking',
            destination_account_id: 'savings',
            amount: 100000,
            date: '2026-12-01',
            frequency: 'monthly',
        },
        change: null,
        accounts: [
            {
                id: 'checking',
                name: 'Checking',
                currencyCode: 'EUR',
                role: 'from',
                threshold: 0,
                months: [
                    {
                        month: '2026-11',
                        before: 100000,
                        after: 100000,
                        beforeMin: 100000,
                        afterMin: 100000,
                    },
                    {
                        month: '2026-12',
                        before: 100000,
                        after: 0,
                        beforeMin: 100000,
                        afterMin: 0,
                    },
                    {
                        month: '2027-01',
                        before: 100000,
                        after: -100000,
                        beforeMin: 100000,
                        afterMin: -100000,
                    },
                ],
            },
            {
                id: 'savings',
                name: 'Savings',
                currencyCode: 'EUR',
                role: 'to',
                threshold: null,
                months: [
                    {
                        month: '2026-11',
                        before: 900000,
                        after: 900000,
                        beforeMin: 900000,
                        afterMin: 900000,
                    },
                    {
                        month: '2026-12',
                        before: 900000,
                        after: 1000000,
                        beforeMin: 900000,
                        afterMin: 1000000,
                    },
                    {
                        month: '2027-01',
                        before: 900000,
                        after: 1100000,
                        beforeMin: 900000,
                        afterMin: 1100000,
                    },
                ],
            },
        ],
        verdict: {
            level: 'worsens',
            reason: 'alert',
            alert: {
                effect: 'creates',
                accountId: 'checking',
                accountName: 'Checking',
                month: '2027-01',
            },
            lowest: {
                accountId: 'checking',
                accountName: 'Checking',
                currencyCode: 'EUR',
                before: 100000,
                after: -100000,
                monthsBelowBefore: 0,
                monthsBelowAfter: 1,
            },
            netWorth: {
                month: '2027-01',
                before: 1000000,
                after: 1000000,
                currencyCode: 'EUR',
            },
        },
        baseline: [
            { month: '2026-11', close: 100000 },
            { month: '2026-12', close: 100000 },
            { month: '2027-01', close: 100000 },
        ],
    };

    function renderSimulating(
        data: ForecastData | ForecastAllData,
        simulated: ForecastSimulation = simulation,
    ) {
        return render(
            <ForecastPage
                forecast={data}
                projectionInput={input}
                simulation={simulated}
                reviewPrompt={{ hasLines: true, reviewed: false }}
                newSuggestionCount={0}
            />,
        );
    }

    function lastVisit() {
        return visit.mock.calls.at(-1) as [
            string,
            { method: string; data: Record<string, unknown>; only: string[] },
        ];
    }

    function bar(): HTMLElement {
        return document.querySelector(
            '[data-test="forecast-simulation-bar"]',
        ) as HTMLElement;
    }

    it('shows what is simulated and what it does to each account it moves', () => {
        renderSimulating(allForecast());

        expect(bar()).toHaveTextContent('Simulation not saved');
        expect(bar()).toHaveTextContent(
            'Transfer · €1000 · Monthly · Checking → Savings · from December',
        );
        expect(bar()).toHaveClass('sticky');
        expect(
            document.querySelector('[data-test="forecast-simulation-verdict"]'),
        ).toHaveTextContent('Worsens your situation');
        expect(
            document.querySelector('[data-test="forecast-simulation-verdict"]'),
        ).toHaveClass('text-warning');
        expect(bar()).toHaveTextContent(
            'Checking goes below its minimum in January',
        );
        expect(
            document.querySelectorAll('[data-test="forecast-kpi-simulated"]'),
        ).toHaveLength(3);
        expect(
            document.querySelector(
                '[data-test="forecast-chart-baseline-legend"]',
            ),
        ).toHaveTextContent('Without the simulation');

        const cards = document.querySelectorAll(
            '[data-test="forecast-simulation-account"]',
        );
        expect(cards).toHaveLength(2);
        expect(cards[0]).toHaveTextContent('The money leaves it');
        expect(cards[0]).toHaveTextContent('€-2000 against not simulating it');
        expect(cards[0]).toHaveTextContent(
            'It falls under €0 in January and reaches €-1000',
        );
        expect(cards[1]).toHaveTextContent('The money arrives here');
        expect(cards[1]).toHaveTextContent('+€2000 against not simulating it');
        expect(cards[1]).toHaveTextContent('Without the simulation: €9000');
    });

    it('discards the simulation or keeps it in the plan', () => {
        renderSimulating(allForecast());

        visit.mockClear();
        fireEvent.click(within(bar()).getByRole('button', { name: 'Discard' }));
        expect(lastVisit()[0]).toBe('/forecast/simulation');
        expect(lastVisit()[1].method).toBe('delete');

        fireEvent.click(
            within(bar()).getByRole('button', { name: 'Keep it in my plan' }),
        );
        expect(lastVisit()[0]).toBe('/forecast/simulation/apply');
        expect(lastVisit()[1].method).toBe('post');
        expect(lastVisit()[1].only).toEqual([
            'forecast',
            'projectionInput',
            'simulation',
        ]);
    });

    it.each([
        [
            'fixes the warning',
            {
                level: 'improves',
                reason: 'alert',
                alert: { effect: 'fixes', accountName: 'Checking' },
            },
            'Improves your situation',
            'text-success',
            'It fixes the warning: Checking no longer goes below its minimum',
        ],
        [
            'eases the warning',
            {
                level: 'improves',
                reason: 'alert',
                alert: { effect: 'eases', accountName: 'Checking' },
            },
            'Improves your situation',
            'text-success',
            "It eases the warning on Checking, but doesn't fix it",
        ],
        [
            'moves money into an account that grows',
            {
                level: 'improves',
                reason: 'growth',
                alert: { effect: 'none' },
                netWorth: {
                    month: '2027-01',
                    before: 1000000,
                    after: 1004500,
                    currencyCode: 'EUR',
                },
            },
            'Improves your situation',
            'text-success',
            '+€45 of estimated growth by January',
        ],
        [
            'lowers the net worth',
            {
                level: 'worsens',
                reason: 'netWorth',
                alert: { effect: 'unchanged' },
                netWorth: {
                    month: '2027-01',
                    before: 1000000,
                    after: 950000,
                    currencyCode: 'EUR',
                },
            },
            'Worsens your situation',
            'text-muted-foreground',
            '€500 less in your accounts by the end of January · the warning stays as it is',
        ],
        [
            'moves money with no growth',
            { level: 'neutral', reason: 'lowest', alert: { effect: 'none' } },
            'Neutral, but watch Checking',
            'text-foreground',
            "Checking's lowest point drops to €-1000",
        ],
    ] as const)(
        'says the simulation %s',
        (_, verdict, headline, tone, detail) => {
            renderSimulating(allForecast(), {
                ...simulation,
                verdict: {
                    ...simulation.verdict,
                    ...verdict,
                    alert: {
                        ...simulation.verdict.alert,
                        ...verdict.alert,
                    },
                },
            });

            const line = document.querySelector(
                '[data-test="forecast-simulation-verdict"]',
            );
            expect(line).toHaveTextContent(headline);
            expect(line).toHaveClass(tone);
            expect(bar()).toHaveTextContent(detail);
        },
    );

    it('shows only a compact bar on an account the simulation does not move', () => {
        renderSimulating(forecast(), {
            ...simulation,
            accounts: [simulation.accounts[1]],
            baseline: null,
        });

        expect(bar()).toBeNull();
        expect(
            document.querySelector('[data-test="forecast-simulation-account"]'),
        ).toBeNull();
        expect(
            document.querySelector('[data-test="forecast-kpi-simulated"]'),
        ).toBeNull();
        const elsewhere = document.querySelector(
            '[data-test="forecast-simulation-elsewhere"]',
        ) as HTMLElement;
        expect(elsewhere).toHaveTextContent(
            "There is an unsaved simulation · it doesn't affect this account",
        );
        expect(
            within(elsewhere).getByRole('link', { name: 'See it' }),
        ).toHaveAttribute('href', expect.stringContaining('account=savings'));

        visit.mockClear();
        fireEvent.click(
            within(elsewhere).getByRole('button', {
                name: 'Keep it in my plan',
            }),
        );
        expect(lastVisit()[0]).toBe('/forecast/simulation/apply');
    });

    it('opens the sheet on the simulated line and simulates it again', () => {
        renderSimulating(forecast());

        fireEvent.click(within(bar()).getByRole('button', { name: 'Edit' }));
        const sheet = document.querySelector(
            '[data-test="forecast-add-sheet"]',
        ) as HTMLElement;
        expect(sheet).toHaveTextContent('Add to the plan');
        expect(
            within(sheet).getByRole('button', {
                name: 'See it first in the forecast',
            }),
        ).toHaveAttribute('data-variant', 'default');
        expect(
            within(sheet).getByRole('button', { name: 'Keep it in my plan' }),
        ).toHaveAttribute('data-variant', 'outline');
        expect(
            (within(sheet).getByLabelText('Amount') as HTMLInputElement).value,
        ).toMatch(/^1[,.]?000([.,]00)?$/);

        visit.mockClear();
        fireEvent.click(
            within(sheet).getByRole('button', {
                name: 'See it first in the forecast',
            }),
        );
        expect(lastVisit()[0]).toBe('/forecast/simulation');
        expect(lastVisit()[1].method).toBe('post');
        expect(lastVisit()[1].data).toMatchObject({
            type: 'transfer',
            account_id: 'checking',
            destination_account_id: 'savings',
            amount: 100000,
            date: '2026-12-01',
            frequency: 'monthly',
        });
    });

    it('says when an account is already short and edits a transfer out of the app as one', () => {
        render(
            <ForecastPage
                forecast={forecast()}
                projectionInput={input}
                simulation={{
                    fields: {
                        ...simulation.fields!,
                        destination_account_id: null,
                    },
                    change: null,
                    accounts: [
                        {
                            ...simulation.accounts[0],
                            months: simulation.accounts[0].months.map(
                                (month) => ({ ...month, beforeMin: -5000 }),
                            ),
                        },
                    ],
                    verdict: simulation.verdict,
                    baseline: simulation.baseline,
                }}
                reviewPrompt={{ hasLines: true, reviewed: false }}
                newSuggestionCount={0}
            />,
        );

        expect(
            document.querySelector('[data-test="forecast-simulation-account"]'),
        ).toHaveTextContent(
            'It already falls under €0 without it; with it, it reaches €-1000',
        );

        fireEvent.click(within(bar()).getByRole('button', { name: 'Edit' }));
        visit.mockClear();
        fireEvent.click(
            within(
                document.querySelector(
                    '[data-test="forecast-add-sheet"]',
                ) as HTMLElement,
            ).getByRole('button', { name: 'See it first in the forecast' }),
        );
        expect(lastVisit()[1].data).toMatchObject({
            type: 'transfer',
            destination_account_id: null,
            destination_external: true,
        });
    });

    it('keeps the line as changed in the sheet opened from the bar', () => {
        renderSimulating(forecast());

        fireEvent.click(within(bar()).getByRole('button', { name: 'Edit' }));
        const sheet = document.querySelector(
            '[data-test="forecast-add-sheet"]',
        ) as HTMLElement;
        fireEvent.change(within(sheet).getByLabelText('Amount'), {
            target: { value: '500' },
        });

        visit.mockClear();
        fireEvent.click(
            within(sheet).getByRole('button', { name: 'Keep it in my plan' }),
        );
        expect(lastVisit()[0]).toBe('/forecast/simulation/keep');
        expect(lastVisit()[1].data).toMatchObject({
            type: 'transfer',
            amount: 50000,
        });
    });

    it('tells a simulated change and reopens the line sheet on it', () => {
        const rent = line({ simulated: true });
        renderSimulating(forecast(), {
            ...simulation,
            fields: null,
            change: {
                itemId: 'rent',
                name: 'Rent',
                accountId: 'checking',
                before: 190000,
                definition: rent.definition,
                fields: {
                    scope: 'from_here',
                    occurrence_date: '2027-01-05',
                    amount: 250000,
                },
            },
        });

        expect(bar()).toHaveTextContent(
            'Rent · €1900 → €2500 · Monthly · from January',
        );

        fireEvent.click(within(bar()).getByRole('button', { name: 'Edit' }));
        const sheet = document.querySelector(
            '[data-test="forecast-line-sheet"]',
        ) as HTMLElement;
        expect(sheet).toHaveTextContent('Rent · January 2027');
        expect(sheet).toHaveTextContent('Before: €1900');
        expect(within(sheet).getByLabelText('Amount')).toHaveValue('2500.00');
        expect(
            within(sheet).queryByRole('button', {
                name: 'Stop forecasting it',
            }),
        ).toBeNull();

        visit.mockClear();
        fireEvent.click(
            within(sheet).getByRole('button', { name: 'Keep it in my plan' }),
        );
        expect(lastVisit()[0]).toBe('/forecast/simulation/items/rent/keep');
        expect(lastVisit()[1].data).toMatchObject({
            scope: 'from_here',
            occurrence_date: '2027-01-05',
            amount: 250000,
        });
    });

    it('adds a line directly, or shows it in the forecast first without storing it', () => {
        render(
            <ForecastPage
                forecast={forecast()}
                projectionInput={input}
                simulation={null}
                reviewPrompt={{ hasLines: true, reviewed: false }}
                newSuggestionCount={0}
            />,
        );

        expect(bar()).toBeNull();
        fireEvent.click(document.querySelector('[data-test="forecast-add"]')!);
        const sheet = document.querySelector(
            '[data-test="forecast-add-sheet"]',
        ) as HTMLElement;
        // One note, and no preview until there is an amount.
        expect(sheet.querySelectorAll('svg.lucide-info')).toHaveLength(1);
        expect(
            sheet.querySelector('[data-test="forecast-before-after"]'),
        ).toBeNull();
        expect(sheet).not.toHaveTextContent('Nothing is saved yet');
        fireEvent.change(within(sheet).getByLabelText('Name'), {
            target: { value: 'New laptop' },
        });
        fireEvent.change(within(sheet).getByLabelText('Amount'), {
            target: { value: '1500' },
        });
        expect(
            sheet.querySelector('[data-test="forecast-before-after"]'),
        ).not.toBeNull();
        expect(
            within(sheet).getByRole('button', { name: 'Add to the plan' }),
        ).toHaveAttribute('data-variant', 'default');

        visit.mockClear();
        fireEvent.click(
            within(sheet).getByRole('button', { name: 'Add to the plan' }),
        );
        expect(lastVisit()[0]).toBe('/forecast/items');

        fireEvent.click(document.querySelector('[data-test="forecast-add"]')!);
        const again = document.querySelector(
            '[data-test="forecast-add-sheet"]',
        ) as HTMLElement;
        fireEvent.change(within(again).getByLabelText('Name'), {
            target: { value: 'New laptop' },
        });
        fireEvent.change(within(again).getByLabelText('Amount'), {
            target: { value: '1500' },
        });
        visit.mockClear();
        fireEvent.click(
            within(again).getByRole('button', {
                name: 'See it first in the forecast',
            }),
        );
        expect(lastVisit()[0]).toBe('/forecast/simulation');
        expect(lastVisit()[1].data).toMatchObject({
            type: 'expense',
            name: 'New laptop',
            amount: 150000,
        });
    });
});
