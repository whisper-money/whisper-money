import {
    recurringCharge,
    recurringChargeSuggestion,
} from '@/lib/forecast/recurring-charge-fixtures';
import {
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
    type RecurringChargeHistory,
    type RecurringLinkCandidates,
} from '@/types/forecast';
import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
    within,
} from '@testing-library/react';
import { toast } from 'sonner';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { RecurringChargesPanel } from './recurring-charges-panel';

const router = vi.hoisted(() => ({ visit: vi.fn(), reload: vi.fn() }));
const mobile = vi.hoisted(() => ({ value: false }));

vi.mock('@inertiajs/react', () => ({ router }));

vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => mobile.value }));

vi.mock('@/hooks/use-format-amount', () => ({
    useFormatAmount: () => ({
        formatAmount: (amount: number, currency: string) =>
            `${currency} ${amount / 100}`,
    }),
}));

vi.mock('@/components/ui/amount-display', () => ({
    AmountDisplay: ({ amountInCents }: { amountInCents: number }) => (
        <span>{amountInCents}</span>
    ),
}));

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en' }));

vi.mock('sonner', () => ({ toast: { error: vi.fn(), success: vi.fn() } }));

/** A €11.99 monthly subscription, due well in the future. */
function charge(
    overrides: Parameters<typeof recurringCharge>[0],
): ForecastRecurringCharge {
    return recurringCharge({
        amount: 1199,
        monthly: 1199,
        yearly: 14388,
        nextChargeOn: '2099-12-24',
        ...overrides,
    });
}

const fixed = { kind: 'fixed' } as const;

function data(
    charges: ForecastRecurringCharge[],
    dismissed: ForecastRecurringCharges['dismissed'] = [],
    suggestions: ForecastRecurringCharges['suggestions'] = [],
): ForecastRecurringCharges {
    return {
        charges,
        totals: [{ currencyCode: 'EUR', monthly: 104710, yearly: 1256520 }],
        unreviewedCount: charges.length,
        dismissed,
        suggestions,
    };
}

/** The visit's options, after its `onSuccess` ran. */
function succeedLastVisit(): Record<string, unknown> {
    const [, options] = router.visit.mock.calls.at(-1)!;
    options.onSuccess?.();

    return options;
}

/** Clicks "Undo" on the toast the last dismissal showed. */
function undoLastToast() {
    const [, toastOptions] = vi.mocked(toast.success).mock.calls.at(-1)!;
    (
        toastOptions as unknown as { action: { onClick: () => void } }
    ).action.onClick();
}

function rows(): HTMLElement[] {
    return [
        ...document.querySelectorAll<HTMLElement>(
            '[data-test="recurring-charge"]',
        ),
    ];
}

function rowOf(name: string): HTMLElement {
    const row = rows().find((element) => element.textContent?.includes(name));

    if (row === undefined) {
        throw new Error(`No row for ${name}`);
    }

    return row;
}

function tab(value: string): HTMLElement {
    const element = document.querySelector<HTMLElement>(
        `[data-test="recurring-tab-${value}"]`,
    );

    if (element === null) {
        throw new Error(`No tab ${value}`);
    }

    return element;
}

function renderPanel(
    recurringCharges: ForecastRecurringCharges | undefined,
    highlightedKey: string | null = null,
    open = true,
) {
    return render(
        <RecurringChargesPanel
            open={open}
            onOpenChange={() => {}}
            recurringCharges={recurringCharges}
            highlightedKey={highlightedKey}
        />,
    );
}

/** Gym's last 12 months: nothing until September, then €45 a month. */
const gymHistory: RecurringChargeHistory = {
    months: [
        '2025-12',
        '2026-01',
        '2026-02',
        '2026-03',
        '2026-04',
        '2026-05',
        '2026-06',
        '2026-07',
        '2026-08',
        '2026-09',
        '2026-10',
        '2026-11',
    ].map((month) => ({
        month,
        amount: month >= '2026-09' ? 4500 : 0,
        count: month >= '2026-09' ? 1 : 0,
    })),
    transactions: ['2026-11-02', '2026-10-02', '2026-09-02'].map((date) => ({
        id: `gym-${date}`,
        linkId: null,
        date,
        description: 'GYM BASIC FIT',
        accountName: 'Checking',
        categoryName: 'Leisure',
        amount: -4500,
        currencyCode: 'EUR',
    })),
    concepts: [
        {
            id: null,
            name: 'GYM BASIC FIT',
            firstDate: '2026-09-02',
            lastDate: '2026-11-02',
            count: 3,
            source: null,
        },
    ],
    canLinkConcepts: true,
    lastCharge: 4500,
    total: 13500,
    average: 4500,
};

/** The same once the bank renamed it in November, and the user linked that. */
const linkedGymHistory: RecurringChargeHistory = {
    ...gymHistory,
    transactions: gymHistory.transactions.map((transaction, index) =>
        index === 0
            ? { ...transaction, linkId: 'link-1', description: 'BF CLUBS' }
            : transaction,
    ),
    concepts: [
        { ...gymHistory.concepts[0], lastDate: '2026-10-02', count: 2 },
        {
            id: 'link-1',
            name: 'BF CLUBS',
            firstDate: '2026-11-02',
            lastDate: '2026-11-02',
            count: 1,
            source: 'user',
        },
    ],
};

const candidates: RecurringLinkCandidates = {
    match: {
        id: 'tx-clubs',
        date: '2026-12-02',
        name: 'BF CLUBS',
        description: 'BF CLUBS',
        sourceText: 'BF CLUBS',
        chargeName: null,
        amount: -4500,
        currencyCode: 'EUR',
        count: 1,
        reason: 'same_amount',
    },
    others: [
        {
            id: 'tx-market',
            date: '2026-12-01',
            name: 'MARKET',
            description: 'MARKET',
            sourceText: 'MARKET 24H',
            chargeName: 'Groceries',
            amount: -3524,
            currencyCode: 'EUR',
            count: 4,
        },
    ],
};

/** Answers a charge's history, and its picker with `candidates`. */
function answerPicker(
    answer: (search: string) => RecurringLinkCandidates = () => candidates,
) {
    const fetchMock = vi.fn((input: string) => {
        const url = new URL(input, 'http://localhost');
        const body = url.pathname.endsWith('/link-candidates')
            ? answer(url.searchParams.get('search') ?? '')
            : gymHistory;

        return Promise.resolve(
            new Response(JSON.stringify(body), { status: 200 }),
        );
    });
    vi.stubGlobal('fetch', fetchMock);

    return fetchMock;
}

function byTest(name: string): HTMLElement | null {
    return document.querySelector<HTMLElement>(`[data-test="${name}"]`);
}

async function openPicker() {
    openRow('Gym');
    fireEvent.click(
        await screen.findByRole('button', { name: 'Add a transaction' }),
    );
}

function answerHistory(history: RecurringChargeHistory | null) {
    const fetchMock = vi.fn(() =>
        Promise.resolve(
            history === null
                ? new Response('', { status: 500 })
                : new Response(JSON.stringify(history), { status: 200 }),
        ),
    );
    vi.stubGlobal('fetch', fetchMock);

    return fetchMock;
}

function detail(): HTMLElement | null {
    return document.querySelector<HTMLElement>(
        '[data-test="recurring-charge-detail"]',
    );
}

function openRow(name: string) {
    fireEvent.click(
        within(rowOf(name)).getByRole('button', {
            name: new RegExp(`^${name}`),
        }),
    );
}

const charges = [
    charge({ key: 'Loan', ...fixed, amount: 32314 }),
    charge({ key: 'Spotify', transactionIds: ['tx-spotify'] }),
    charge({ key: 'Home insurance', ...fixed }),
    charge({ key: 'iCloud' }),
    charge({ key: 'Gym' }),
];

beforeEach(() => {
    router.visit.mockReset();
    vi.mocked(toast.error).mockReset();
    vi.mocked(toast.success).mockReset();
    vi.unstubAllGlobals();
    mobile.value = false;
});

describe('RecurringChargesPanel', () => {
    it('shows a skeleton until the deferred charges come', () => {
        renderPanel(undefined);

        expect(
            screen.getByRole('heading', { name: 'Recurring charges' }),
        ).toBeTruthy();
        expect(
            document.querySelector('[data-test="recurring-loading"]'),
        ).not.toBe(null);
        expect(rows()).toHaveLength(0);
    });

    it('says a charge opens to what it has cost, with no word of the forecast', () => {
        renderPanel(data([]));

        expect(
            screen.getByText(
                'The charges that repeat in your accounts. Open one to see what it has cost you month by month.',
            ),
        ).toBeTruthy();
        expect(screen.queryByText(/forecast/i)).toBeNull();
    });

    it('says when nothing repeats', () => {
        renderPanel(data([]));

        expect(screen.getByText('Nothing repeats yet')).toBeTruthy();
    });

    it('totals what the charges cost a month and a year', () => {
        renderPanel(data(charges));

        const monthly = document.querySelector<HTMLElement>(
            '[data-test="recurring-total-monthly"]',
        )!;
        const yearly = document.querySelector<HTMLElement>(
            '[data-test="recurring-total-yearly"]',
        )!;

        expect(within(monthly).getByText('Per month')).toBeTruthy();
        expect(within(monthly).getByText('104710')).toBeTruthy();
        expect(within(yearly).getByText('Per year')).toBeTruthy();
        expect(within(yearly).getByText('1256520')).toBeTruthy();
    });

    it('counts and filters the charges by tab', () => {
        renderPanel(data(charges));

        expect(tab('all').textContent).toBe('All (charges) · 5');
        expect(tab('subscription').textContent).toBe('Subscriptions · 3');
        expect(tab('fixed').textContent).toBe('Fixed (charges) · 2');
        expect(rows()).toHaveLength(5);

        fireEvent.click(tab('fixed'));
        expect(rows().map((row) => row.textContent)).toEqual([
            expect.stringContaining('Loan'),
            expect.stringContaining('Home insurance'),
        ]);

        fireEvent.click(tab('subscription'));
        expect(rows()).toHaveLength(3);
    });

    it('tells subscriptions from fixed charges on the All tab only', () => {
        renderPanel(data(charges));

        const kindOf = (name: string) =>
            rowOf(name).querySelector('[data-test^="recurring-kind-"]')
                ?.textContent;

        expect(kindOf('Spotify')).toBe('Subscription (charge)');
        expect(kindOf('Loan')).toBe('Fixed (charge)');

        fireEvent.click(tab('fixed'));
        expect(kindOf('Loan')).toBeUndefined();
    });

    it('offers no keep, drop, undo or menu on a charge', () => {
        renderPanel(data(charges));

        expect(
            screen.queryByRole('button', {
                name: /Keep|dropping|Undo|More for/,
            }),
        ).toBe(null);
    });

    it('asks what an unclassified charge is, and files it with one tap', () => {
        renderPanel(
            data([
                charge({ key: 'Gym', kind: null, kindSource: null }),
                charge({ key: 'Spotify' }),
            ]),
        );

        const gym = rowOf('Gym');

        expect(
            gym.querySelector('[data-test="recurring-kind-unclassified"]')
                ?.textContent,
        ).toBe('Unclassified (charge)');
        expect(within(gym).getByText('What is it?')).toBeTruthy();
        expect(within(rowOf('Spotify')).queryByText('What is it?')).toBe(null);
        expect(tab('subscription').textContent).toBe('Subscriptions · 1');
        expect(tab('fixed').textContent).toBe('Fixed (charges) · 0');

        for (const [label, kind] of [
            ['Subscription (charge)', 'subscription'],
            ['Fixed (charge)', 'fixed'],
        ] as const) {
            fireEvent.click(within(gym).getByRole('button', { name: label }));

            const [url, options] = router.visit.mock.calls.at(-1)!;

            expect(url).toBe('/forecast/recurring-charges/kinds');
            expect(options).toMatchObject({
                method: 'put',
                data: { key: 'Gym', kind },
                only: ['recurringCharges'],
                preserveScroll: true,
                preserveState: true,
            });
        }
    });

    it('dismisses an unclassified charge from its row, with a toast that undoes it', () => {
        renderPanel(
            data([charge({ key: 'Bazar', kind: null, kindSource: null })]),
        );

        fireEvent.click(
            within(rowOf('Bazar')).getByRole('button', {
                name: 'Not recurring',
            }),
        );

        expect(succeedLastVisit()).toMatchObject({
            method: 'put',
            data: { key: 'Bazar', kind: 'not_recurring' },
            only: ['recurringCharges'],
        });
        expect(vi.mocked(toast.success).mock.calls[0][1]).toMatchObject({
            action: { label: 'Undo' },
        });

        undoLastToast();

        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            method: 'put',
            data: { key: 'Bazar', kind: null },
        });
    });

    it('lists dismissed charges collapsed at the bottom, and restores one unclassified', () => {
        renderPanel(
            data(charges, [
                {
                    key: 'Bazar',
                    name: 'Bazar La Naval',
                    accountName: 'Checking',
                    currencyCode: 'EUR',
                    frequency: 'quarterly',
                    amount: 510,
                },
            ]),
        );

        expect(rows()).toHaveLength(charges.length);
        expect(screen.queryByText('Bazar La Naval')).toBe(null);

        fireEvent.click(screen.getByRole('button', { name: 'Dismissed (1)' }));
        fireEvent.click(screen.getByRole('button', { name: 'Restore' }));

        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            method: 'put',
            data: { key: 'Bazar', kind: null },
            only: ['recurringCharges'],
        });
    });

    it('shows no dismissed section while nothing was dismissed', () => {
        renderPanel(data(charges));

        expect(
            document.querySelector('[data-test="recurring-dismissed"]'),
        ).toBe(null);
    });

    it('keeps the dismissed charges in reach when nothing else repeats', () => {
        renderPanel(
            data(
                [],
                [
                    {
                        key: 'Bazar',
                        name: 'Bazar La Naval',
                        accountName: null,
                        currencyCode: 'EUR',
                        frequency: 'quarterly',
                        amount: 510,
                    },
                ],
            ),
        );

        expect(screen.getByText('No recurring charges left')).toBeTruthy();
        expect(
            screen.getByRole('button', { name: 'Dismissed (1)' }),
        ).toBeTruthy();
    });

    it("classifies from a row's pills without opening the charge", () => {
        answerHistory(gymHistory);
        renderPanel(
            data([charge({ key: 'Gym', kind: null, kindSource: null })]),
        );

        const open = within(rowOf('Gym')).getByRole('button', {
            name: /^Gym/,
        });

        expect(
            within(open).queryByRole('button', { name: 'Fixed (charge)' }),
        ).toBe(null);
        fireEvent.click(
            within(rowOf('Gym')).getByRole('button', {
                name: 'Fixed (charge)',
            }),
        );
        expect(detail()).toBe(null);
    });

    it('opens a charge in place of the list, and goes back to it', async () => {
        const fetchMock = answerHistory(gymHistory);
        renderPanel(data(charges));

        fireEvent.click(tab('subscription'));
        const opener = within(rowOf('Gym')).getByRole('button', {
            name: /^Gym/,
        });
        opener.focus();
        openRow('Gym');

        expect(document.activeElement).toBe(
            screen.getByRole('button', { name: 'Recurring charges' }),
        );
        expect(fetchMock).toHaveBeenCalledWith(
            '/forecast/recurring-charges/Gym',
            expect.anything(),
        );
        expect(detail()).not.toBe(null);
        expect(
            document.querySelector('[data-test="recurring-detail-loading"]'),
        ).not.toBe(null);
        expect(screen.getByRole('heading', { name: 'Gym' })).toBeTruthy();
        expect(
            screen.getByText('Monthly · Checking · next on Dec 24'),
        ).toBeTruthy();
        expect(
            document.querySelector('[data-test="recurring-charges-list"]')
                ?.parentElement?.parentElement?.className,
        ).toContain('hidden');

        await screen.findAllByText('GYM BASIC FIT');
        const value = (test: string) =>
            document.querySelector(`[data-test="recurring-detail-${test}"]`)
                ?.lastElementChild?.textContent;

        expect(value('last')).toBe('-4500');
        expect(value('average')).toBe('-4500');
        expect(value('total')).toBe('-13500');
        expect(screen.getByText('Transactions · 3')).toBeTruthy();
        expect(
            document.querySelectorAll(
                '[data-test="recurring-detail-transaction"]',
            ),
        ).toHaveLength(3);

        fireEvent.click(
            screen.getByRole('button', { name: 'Recurring charges' }),
        );

        expect(detail()).toBe(null);
        expect(
            screen.getByRole('heading', { name: 'Recurring charges' }),
        ).toBeTruthy();
        // Back on the tab it was on, on the row that opened the charge.
        expect(tab('subscription').getAttribute('aria-checked')).toBe('true');
        expect(document.activeElement).toBe(opener);
    });

    it("asks an unclassified charge's kind with two big buttons", async () => {
        answerHistory(gymHistory);
        renderPanel(
            data([charge({ key: 'Gym', kind: null, kindSource: null })]),
        );
        openRow('Gym');

        expect(
            document.querySelector(
                '[data-test="recurring-detail-kind-unclassified"]',
            )?.textContent,
        ).toBe('Unclassified (charge)');
        expect(screen.getByText('What kind of charge is it?')).toBeTruthy();
        expect(
            document.querySelector(
                '[data-test="recurring-detail-switch-kind"]',
            ),
        ).toBe(null);

        fireEvent.click(
            document.querySelector<HTMLElement>(
                '[data-test="recurring-detail-classify-subscription"]',
            )!,
        );

        const [url, options] = router.visit.mock.calls.at(-1)!;

        expect(url).toBe('/forecast/recurring-charges/kinds');
        expect(options).toMatchObject({
            method: 'put',
            data: { key: 'Gym', kind: 'subscription' },
            only: ['recurringCharges'],
        });
        await screen.findAllByText('GYM BASIC FIT');
    });

    it('dismisses an opened charge, goes back to the list, and undoes back to its kind', async () => {
        answerHistory(gymHistory);
        const gym = charge({ key: 'Gym', ...fixed, kindSource: 'user' });
        const { rerender } = renderPanel(data([gym]));
        openRow('Gym');
        await screen.findAllByText('GYM BASIC FIT');

        fireEvent.click(
            document.querySelector<HTMLElement>(
                '[data-test="recurring-detail-not-recurring"]',
            )!,
        );

        expect(succeedLastVisit()).toMatchObject({
            data: { key: 'Gym', kind: 'not_recurring' },
        });

        rerender(
            <RecurringChargesPanel
                open
                onOpenChange={() => {}}
                recurringCharges={data(
                    [],
                    [
                        {
                            key: 'Gym',
                            name: 'Gym',
                            accountName: null,
                            currencyCode: 'EUR',
                            frequency: 'monthly',
                            amount: 1199,
                        },
                    ],
                )}
                highlightedKey={null}
            />,
        );

        await waitFor(() => expect(detail()).toBe(null));

        undoLastToast();

        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            data: { key: 'Gym', kind: 'fixed' },
        });
    });

    it("moves a classified charge to the other kind, and shows the AI's mark", async () => {
        answerHistory(gymHistory);
        const { rerender } = renderPanel(
            data([charge({ key: 'Gym', kindSource: 'ai' })]),
        );
        openRow('Gym');

        expect(
            document.querySelector(
                '[data-test="recurring-detail-kind-subscription"] [data-test="recurring-kind-ai"]',
            ),
        ).not.toBe(null);
        expect(screen.queryByText('What kind of charge is it?')).toBe(null);

        fireEvent.click(screen.getByRole('radio', { name: 'Fixed (charge)' }));

        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            data: { key: 'Gym', kind: 'fixed' },
        });

        // The reload brings it back fixed: the detail follows it.
        rerender(
            <RecurringChargesPanel
                open
                onOpenChange={() => {}}
                recurringCharges={data([
                    charge({ key: 'Gym', kind: 'fixed', kindSource: 'user' }),
                ])}
                highlightedKey={null}
            />,
        );

        expect(
            document.querySelector('[data-test="recurring-detail-kind-fixed"]'),
        ).not.toBe(null);
        await screen.findAllByText('GYM BASIC FIT');
    });

    it('says so when the charge cannot be loaded', async () => {
        answerHistory(null);
        renderPanel(data(charges));
        openRow('Gym');

        await waitFor(() => expect(toast.error).toHaveBeenCalled());
        expect(screen.getByText('Could not load this charge.')).toBeTruthy();

        answerHistory(gymHistory);
        fireEvent.click(screen.getByRole('button', { name: 'Try again' }));

        await screen.findAllByText('GYM BASIC FIT');
    });

    it('goes back to the list when it closes', () => {
        answerHistory(gymHistory);
        const { rerender } = renderPanel(data(charges));
        openRow('Gym');

        expect(detail()).not.toBe(null);

        const panel = (open: boolean) => (
            <RecurringChargesPanel
                open={open}
                onOpenChange={() => {}}
                recurringCharges={data(charges)}
                highlightedKey={null}
            />
        );
        rerender(panel(false));
        rerender(panel(true));

        expect(detail()).toBe(null);
        expect(rows()).toHaveLength(5);
    });

    it('marks the charges the AI classified, on every tab', () => {
        renderPanel(
            data([
                charge({ key: 'Netflix', kindSource: 'ai' }),
                charge({ key: 'Spotify' }),
                charge({ key: 'Unsure', kind: null, kindSource: 'ai' }),
            ]),
        );

        const aiMark = (name: string) =>
            rowOf(name).querySelector('[data-test="recurring-kind-ai"]');

        expect(aiMark('Netflix')?.getAttribute('aria-label')).toBe(
            'Classified by AI',
        );
        expect(aiMark('Spotify')).toBe(null);
        expect(aiMark('Unsure')).toBe(null);

        fireEvent.click(tab('subscription'));
        expect(aiMark('Netflix')).not.toBe(null);
        expect(
            rowOf('Netflix').querySelector(
                '[data-test="recurring-kind-subscription"]',
            )?.textContent,
        ).toBe('');
    });

    it('says when a charge is next, or when it was expected if late', () => {
        renderPanel(
            data([
                charge({ key: 'Spotify', nextChargeOn: '2099-12-24' }),
                charge({ key: 'Late', nextChargeOn: '2020-01-05' }),
            ]),
        );

        expect(rowOf('Spotify').textContent).toContain(
            'Monthly · Checking · next on Dec 24 · ≈ EUR 143.88 a year',
        );
        expect(rowOf('Late').textContent).toContain('expected on Jan 5');
    });

    it('highlights the charge it was opened on, on the All tab', () => {
        const { rerender } = renderPanel(data(charges));

        fireEvent.click(tab('fixed'));
        rerender(
            <RecurringChargesPanel
                open
                onOpenChange={() => {}}
                recurringCharges={data(charges)}
                highlightedKey="Spotify"
            />,
        );

        expect(rows()).toHaveLength(5);
        expect(rowOf('Spotify').dataset.highlighted).toBe('true');
        expect(rowOf('Loan').dataset.highlighted).toBeUndefined();
    });

    it('opens on the charge a menu asked for, with the list behind it', async () => {
        answerHistory(gymHistory);
        const panel = (open: boolean) => (
            <RecurringChargesPanel
                open={open}
                onOpenChange={() => {}}
                recurringCharges={data(charges)}
                highlightedKey="Gym"
                requestedCharge={requested}
            />
        );
        const requested = { key: 'Gym' };
        const { rerender } = render(panel(false));
        rerender(panel(true));

        expect(screen.getByRole('heading', { name: 'Gym' })).toBeTruthy();
        fireEvent.click(
            screen.getByRole('button', { name: 'Recurring charges' }),
        );
        expect(detail()).toBe(null);
        expect(rowOf('Gym').dataset.highlighted).toBe('true');
    });

    it('is a bottom drawer on the phone', () => {
        mobile.value = true;
        renderPanel(data(charges));

        expect(document.querySelector('[data-slot="drawer-content"]')).not.toBe(
            null,
        );
        expect(rows()).toHaveLength(5);
    });

    it('dots the charges that were new when it opened, though the reload says they are seen', () => {
        render(
            <RecurringChargesPanel
                open
                onOpenChange={() => {}}
                recurringCharges={data([
                    charge({ key: 'Netflix', isNew: false }),
                    charge({ key: 'Gym', isNew: false }),
                ])}
                highlightedKey={null}
                newKeys={new Set(['Netflix'])}
            />,
        );

        expect(
            within(rowOf('Netflix')).getByRole('img', { name: 'New' }),
        ).toBeTruthy();
        expect(within(rowOf('Gym')).queryByRole('img', { name: 'New' })).toBe(
            null,
        );
    });

    it('dots the charges new to the user when nobody captured them on opening', () => {
        renderPanel(
            data([
                charge({ key: 'Netflix', isNew: true }),
                charge({ key: 'Gym' }),
            ]),
        );

        expect(
            document.querySelectorAll('[data-test="recurring-charge-new"]'),
        ).toHaveLength(1);
        expect(
            within(rowOf('Netflix')).getByRole('img', { name: 'New' }),
        ).toBeTruthy();
    });
});

describe("a charge's concepts", () => {
    const gym = charge({ key: 'Gym', amount: 4500 });

    it('are listed only once another was linked', async () => {
        answerHistory(gymHistory);
        renderPanel(data([gym]));
        openRow('Gym');
        await screen.findAllByText('GYM BASIC FIT');

        expect(screen.queryByText(/^Concepts/)).toBe(null);
        expect(screen.queryByText('Linked (to a charge)')).toBe(null);
    });

    it('say since when and how many, the linked ones first', async () => {
        answerHistory(linkedGymHistory);
        renderPanel(data([gym]));
        openRow('Gym');
        await screen.findByText('Concepts · 2');

        const rows = [
            ...document.querySelectorAll<HTMLElement>(
                '[data-test="recurring-detail-concept"]',
            ),
        ];
        expect(rows.map((row) => row.textContent)).toEqual([
            'BF CLUBSSince Nov 2, 2026 · 1 transactionUnlink',
            'GYM BASIC FIT2 transactions until Oct 2, 2026',
        ]);
        expect(screen.getAllByText('Linked (to a charge)')).toHaveLength(1);
    });

    it('can be unlinked, with a toast that links them again, and the detail follows', async () => {
        answerHistory(linkedGymHistory);
        const { rerender } = renderPanel(data([gym]));
        openRow('Gym');
        fireEvent.click(
            await screen.findByRole('button', { name: 'Unlink BF CLUBS' }),
        );

        expect(router.visit.mock.calls.at(-1)![0]).toBe(
            '/forecast/recurring-charges/links/link-1',
        );
        expect(succeedLastVisit()).toMatchObject({
            method: 'delete',
            only: ['recurringCharges'],
        });

        answerHistory(gymHistory);
        rerender(
            <RecurringChargesPanel
                open
                onOpenChange={() => {}}
                recurringCharges={data([{ ...gym }])}
                highlightedKey={null}
            />,
        );

        // Loaded again under what was shown, without a skeleton.
        expect(byTest('recurring-detail-loading')).toBe(null);
        await waitFor(() =>
            expect(screen.queryByText('Concepts · 2')).toBe(null),
        );
        expect(detail()).not.toBe(null);

        undoLastToast();

        const [url, options] = router.visit.mock.calls.at(-1)!;
        expect(url).toBe('/forecast/recurring-charges/links');
        expect(options).toMatchObject({
            method: 'post',
            data: { key: 'Gym', transaction_id: 'gym-2026-11-02' },
        });
    });

    it('goes back to the list when the charge is no longer one', async () => {
        answerHistory(linkedGymHistory);
        const { rerender } = renderPanel(data([gym]));
        openRow('Gym');
        await screen.findByText('Concepts · 2');
        const panelWith = (charges: ForecastRecurringCharge[]) => (
            <RecurringChargesPanel
                open
                onOpenChange={() => {}}
                recurringCharges={data(charges)}
                highlightedKey={null}
            />
        );

        rerender(panelWith([charge({ key: 'Spotify' })]));
        expect(detail()).toBe(null);
        expect(rows()).toHaveLength(1);

        // Undone: back in the list, not open over it.
        rerender(panelWith([gym]));
        expect(detail()).toBe(null);
        expect(toast.error).not.toHaveBeenCalled();
    });
});

describe('adding a transaction to a charge', () => {
    const gym = charge({ key: 'Gym', amount: 4500 });

    it('is not offered for a charge recognized only by its amount and day', async () => {
        answerHistory({ ...gymHistory, canLinkConcepts: false });
        renderPanel(data([gym]));
        openRow('Gym');
        await screen.findAllByText('GYM BASIC FIT');

        expect(byTest('recurring-detail-add')).toBe(null);
    });

    it('proposes the one that looks like it, says what linking does, and links it', async () => {
        answerPicker();
        renderPanel(data([gym]));
        await openPicker();

        await screen.findByText('Looks like this one');
        expect(screen.getByText('Same amount and day')).toBeTruthy();
        expect(
            screen
                .getByRole('radio', { name: /BF CLUBS/ })
                .getAttribute('aria-checked'),
        ).toBe('true');
        expect(byTest('recurring-link-consequence')?.textContent).toContain(
            'later charges that arrive as “BF CLUBS”',
        );

        fireEvent.click(byTest('recurring-link-submit')!);
        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            method: 'post',
            data: { key: 'Gym', transaction_id: 'tx-clubs' },
            only: ['recurringCharges'],
        });

        succeedLastVisit();
        await waitFor(() => expect(byTest('recurring-link-picker')).toBe(null));
        await waitFor(() =>
            expect(document.activeElement).toBe(byTest('recurring-detail-add')),
        );
        expect(detail()).not.toBe(null);
        expect(toast.success).toHaveBeenCalledWith(
            '“BF CLUBS” is now part of this recurring charge.',
        );
    });

    it('warns that every transaction with the description joins', async () => {
        answerPicker();
        renderPanel(data([gym]));
        await openPicker();

        fireEvent.click(await screen.findByRole('radio', { name: /MARKET/ }));

        expect(byTest('recurring-link-consequence')?.textContent).toContain(
            'all 4 transactions that arrived as “MARKET 24H”',
        );
        expect(byTest('recurring-link-consequence')?.textContent).toContain(
            'It will move here from the recurring charge “Groceries”.',
        );
    });

    it("shows the server's reason in the picker when it is refused", async () => {
        answerPicker();
        renderPanel(data([gym]));
        await openPicker();
        await screen.findByText('Looks like this one');
        fireEvent.click(byTest('recurring-link-submit')!);

        act(() =>
            router.visit.mock.calls
                .at(-1)![1]
                .onError({ transaction_id: 'It no longer repeats.' }),
        );

        expect(screen.getByRole('alert').textContent).toBe(
            'It no longer repeats.',
        );
        expect(toast.error).not.toHaveBeenCalled();

        fireEvent.click(screen.getByRole('radio', { name: /MARKET/ }));
        expect(screen.queryByRole('alert')).toBe(null);
    });

    it('searches, and links nothing that is not on screen', async () => {
        const fetchMock = answerPicker((search) =>
            search === '' ? candidates : { match: null, others: [] },
        );
        renderPanel(data([gym]));
        await openPicker();
        await screen.findByText('Looks like this one');

        fireEvent.change(screen.getByRole('searchbox'), {
            target: { value: 'nothing ' },
        });

        await screen.findByText(
            'No payment in this account matches your search.',
        );
        expect(fetchMock.mock.calls.at(-1)![0]).toBe(
            '/forecast/recurring-charges/Gym/link-candidates?search=nothing',
        );
        expect(byTest('recurring-link-submit')!.hasAttribute('disabled')).toBe(
            true,
        );
    });

    it('opens over the panel on the phone, and back closes it alone', async () => {
        mobile.value = true;
        answerPicker();
        renderPanel(data([gym]));
        await openPicker();
        await screen.findByText('Looks like this one');

        window.dispatchEvent(new PopStateEvent('popstate'));

        await waitFor(() =>
            expect(byTest('recurring-link-picker')?.dataset.state).not.toBe(
                'open',
            ),
        );
        expect(detail()).not.toBe(null);
    });
});

describe('a charge linked by itself to a new concept', () => {
    const gym = charge({
        key: 'Gym',
        changedConcept: {
            linkId: 'link-1',
            name: 'BF CLUBS',
            since: '2026-11-02',
        },
    });

    it('says so in its detail, and undoes it as unlinking does', async () => {
        answerHistory(linkedGymHistory);
        const { rerender } = renderPanel(data([gym]));
        openRow('Gym');

        const notice = within(byTest('recurring-detail-changed-concept')!);
        expect(
            notice.getByText(
                'Since Nov 2 it arrives as “BF CLUBS”. We linked it for you.',
            ),
        ).toBeTruthy();
        const undo = notice.getByRole('button', { name: 'Undo' });
        // Not before its payments come: they are what links it again.
        expect(undo.hasAttribute('disabled')).toBe(true);
        await screen.findByText('Concepts · 2');

        fireEvent.click(undo);
        expect(router.visit.mock.calls.at(-1)![0]).toBe(
            '/forecast/recurring-charges/links/link-1',
        );
        expect(succeedLastVisit()).toMatchObject({ method: 'delete' });

        rerender(
            <RecurringChargesPanel
                open
                onOpenChange={() => {}}
                recurringCharges={data([{ ...gym, changedConcept: null }])}
                highlightedKey={null}
            />,
        );
        expect(byTest('recurring-detail-changed-concept')).toBe(null);

        undoLastToast();
        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            method: 'post',
            data: { key: 'Gym', transaction_id: 'gym-2026-11-02' },
        });
    });
});

describe('a question about a charge', () => {
    const question = recurringChargeSuggestion({
        chargeKey: 'Gym',
        chargeName: 'GYM BASIC FIT',
        conceptName: 'BF CLUBS',
        transactionId: 'gym-2026-11-02',
    });
    const another = recurringChargeSuggestion({ transactionId: 'another' });
    const answer = { key: 'Gym', transaction_id: 'gym-2026-11-02' };
    const panelWith = (recurringCharges: ForecastRecurringCharges) => (
        <RecurringChargesPanel
            open
            onOpenChange={() => {}}
            recurringCharges={recurringCharges}
            highlightedKey={null}
        />
    );
    const card = () => byTest('recurring-suggestion');
    const click = (name: string) =>
        fireEvent.click(within(card()!).getByRole('button', { name }));

    /** The last visit, from its start to its end, with `recurringCharges` after it. */
    function finishLastVisit(
        rerender: (ui: React.ReactNode) => void,
        recurringCharges: ForecastRecurringCharges,
    ) {
        const [, options] = router.visit.mock.calls.at(-1)!;
        act(() => options.onStart());
        expect(byTest('recurring-suggestion-accept')).toHaveProperty(
            'disabled',
            true,
        );
        expect(byTest('recurring-suggestion-reject')).toHaveProperty(
            'disabled',
            true,
        );
        rerender(panelWith(recurringCharges));
        act(() => {
            options.onSuccess();
            options.onFinish();
        });
    }

    it.each([
        ['same_amount_and_date', 'Same amount, same account and right'],
        ['price_changed', 'but the price is different'],
        ['several_candidates', 'it is not the only one that fits'],
    ] as const)('says why: %s', (reason, text) => {
        renderPanel(data(charges, [], [{ ...question, reason }]));

        expect(card()!.textContent).toContain(text);
    });

    it('compares both payments, one question at a time', () => {
        renderPanel(
            data(charges, [], [{ ...question, amount: 3499 }, another]),
        );

        expect(
            [...card()!.querySelectorAll('dd')].map((side) => side.textContent),
        ).toEqual([
            'GYM BASIC FITChecking · Last: Dec 3, 2026 · -2999',
            'BF CLUBSJan 2, 2027 · -3499',
        ]);
        expect(byTest('recurring-suggestion-remaining')?.textContent).toBe(
            '1 more to review',
        );
    });

    it('is asked though no charge is left in the list', () => {
        renderPanel(data([], [], [question]));

        expect(card()).not.toBe(null);
        expect(screen.getByText('Nothing repeats yet')).toBeTruthy();
    });

    it('links them, moves on to the next, and can be undone', async () => {
        answerHistory(linkedGymHistory);
        const { rerender } = renderPanel(
            data(charges, [], [question, another]),
        );
        click('Yes, link them');

        expect(router.visit.mock.calls.at(-1)![0]).toBe(
            '/forecast/recurring-charges/links',
        );
        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            method: 'post',
            data: answer,
            only: ['recurringCharges'],
        });
        finishLastVisit(rerender, data(charges, [], [another]));

        expect(card()!.textContent).toContain('YOUTUBEPREMIUM');
        expect(document.activeElement).toBe(card());

        act(undoLastToast);
        // Nothing else is sent while the link to undo is looked up.
        expect(byTest('recurring-suggestion-accept')).toHaveProperty(
            'disabled',
            true,
        );
        await waitFor(() =>
            expect(router.visit.mock.calls.at(-1)![0]).toBe(
                '/forecast/recurring-charges/links/link-1',
            ),
        );
    });

    it('takes the user to the charge once linked', () => {
        answerHistory(linkedGymHistory);
        const { rerender } = renderPanel(data([], [], [question]));
        click('Yes, link them');
        finishLastVisit(rerender, data(charges));

        const [, options] = vi.mocked(toast.success).mock.calls.at(-1)!;
        const { cancel } = options as unknown as {
            cancel: { label: string; onClick: () => void };
        };
        expect(cancel.label).toBe('View charge');
        act(() => cancel.onClick());
        expect(screen.getByRole('heading', { name: 'Gym' })).toBeTruthy();
    });

    it('keeps them apart, leaves the focus on the list, and undoing links them', () => {
        const { rerender } = renderPanel(data(charges, [], [question]));
        click('Not the same');

        expect(router.visit.mock.calls.at(-1)![0]).toBe(
            '/forecast/recurring-charges/rejections',
        );
        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            method: 'post',
            data: answer,
        });
        finishLastVisit(rerender, data(charges));

        expect(card()).toBe(null);
        expect(document.activeElement).toBe(
            byTest('recurring-charges-list')!.parentElement,
        );

        undoLastToast();
        expect(router.visit.mock.calls.at(-1)![0]).toBe(
            '/forecast/recurring-charges/links',
        );
        expect(router.visit.mock.calls.at(-1)![1]).toMatchObject({
            data: answer,
        });
    });

    it("shows the server's reason when it is refused, and still asks", () => {
        renderPanel(data(charges, [], [question]));
        click('Yes, link them');

        const [, options] = router.visit.mock.calls.at(-1)!;
        act(() => options.onStart());
        act(() => {
            options.onError({ transaction_id: 'It no longer repeats.' });
            options.onFinish();
        });

        expect(toast.error).toHaveBeenCalledWith('It no longer repeats.');
        expect(document.activeElement).toBe(card());
    });
});
