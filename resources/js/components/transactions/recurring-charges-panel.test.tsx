import { recurringCharge } from '@/lib/forecast/recurring-charge-fixtures';
import {
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
} from '@/types/forecast';
import { fireEvent, render, screen, within } from '@testing-library/react';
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

vi.mock('sonner', () => ({ toast: { error: vi.fn() } }));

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

const fixed = { canDrop: false, kind: 'fixed' } as const;

function data(charges: ForecastRecurringCharge[]): ForecastRecurringCharges {
    return {
        charges,
        totals: [{ currencyCode: 'EUR', monthly: 104710, yearly: 1256520 }],
        unreviewedCount: charges.length,
    };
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
    hasForecast = true,
) {
    return render(
        <RecurringChargesPanel
            open
            onOpenChange={() => {}}
            recurringCharges={recurringCharges}
            highlightedKey={highlightedKey}
            hasForecast={hasForecast}
        />,
    );
}

const charges = [
    charge({ key: 'Loan', ...fixed, amount: 32314 }),
    charge({ key: 'Spotify', transactionIds: ['tx-spotify'] }),
    charge({ key: 'Home insurance', ...fixed }),
    charge({ key: 'iCloud' }),
    charge({
        key: 'Gym',
        drop: { id: 'drop-1', month: '2026-12', reduction: 1199 },
    }),
];

beforeEach(() => {
    router.visit.mockReset();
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

    it('mentions the forecast only to a user who has it', () => {
        const { unmount } = renderPanel(data([]));

        expect(
            screen.getByText(/the forecast stops counting them/),
        ).toBeTruthy();
        unmount();

        renderPanel(data([]), null, false);

        expect(screen.queryByText(/forecast/i)).toBeNull();
        expect(screen.getByText(/Keep the ones you still pay/)).toBeTruthy();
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

    it('offers to drop only subscriptions, and keeps for every charge', () => {
        renderPanel(data(charges));

        expect(
            within(rowOf('Spotify')).getByRole('button', {
                name: 'I’m dropping Spotify',
            }),
        ).toBeTruthy();
        expect(
            within(rowOf('Loan')).queryByRole('button', {
                name: /I’m dropping/,
            }),
        ).toBe(null);
        expect(
            within(rowOf('Loan')).getByRole('button', { name: 'Keep Loan' }),
        ).toBeTruthy();
    });

    it('reads what a dropped charge is with an Undo', () => {
        renderPanel(data(charges));

        const gym = rowOf('Gym');

        expect(
            within(gym).getByText(/^Dropped from/, { selector: 'span' }),
        ).toBeTruthy();
        fireEvent.click(
            within(gym).getByRole('button', { name: 'Undo for Gym' }),
        );

        expect(router.visit).toHaveBeenCalledWith(
            '/forecast/recurring-charges/drops/drop-1',
            expect.objectContaining({
                method: 'delete',
                only: ['recurringCharges'],
            }),
        );
    });

    it('says how much the forecast had left of a drop only to a user who has it', () => {
        const partly = data([
            charge({
                key: 'Gym',
                drop: { id: 'drop-1', month: '2026-12', reduction: 500 },
            }),
        ]);
        const { unmount } = renderPanel(partly);

        expect(
            within(rowOf('Gym')).getByText(/the forecast only had EUR 5 left/),
        ).toBeTruthy();
        unmount();

        renderPanel(partly, null, false);

        expect(rowOf('Gym').textContent).toContain('Dropped from');
        expect(rowOf('Gym').textContent).not.toMatch(/forecast/i);
    });

    it('drops a charge reloading only the charges', () => {
        renderPanel(data(charges));

        fireEvent.click(
            within(rowOf('Spotify')).getByRole('button', {
                name: 'I’m dropping Spotify',
            }),
        );

        const [url, options] = router.visit.mock.calls.at(-1)!;

        expect(url).toBe('/forecast/recurring-charges/drops');
        expect(options).toMatchObject({
            method: 'post',
            data: { key: 'Spotify' },
            only: ['recurringCharges'],
            preserveScroll: true,
            preserveState: true,
        });
    });

    it('moves a charge to the other tab', async () => {
        renderPanel(data(charges));

        for (const [name, kind, label] of [
            ['Spotify', 'fixed', 'Move to Fixed'],
            ['Loan', 'subscription', 'Move to Subscriptions'],
        ] as const) {
            fireEvent.pointerDown(
                within(rowOf(name)).getByRole('button', {
                    name: `More for ${name}`,
                }),
                { button: 0, ctrlKey: false },
            );
            fireEvent.click(
                await screen.findByRole('menuitem', { name: label }),
            );

            const [url, options] = router.visit.mock.calls.at(-1)!;

            expect(url).toBe('/forecast/recurring-charges/kinds');
            expect(options).toMatchObject({
                method: 'put',
                data: { key: name, kind },
                only: ['recurringCharges'],
            });
        }
    });

    it('lists an unclassified charge on All only, offering both tabs', async () => {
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
        expect(
            within(gym).getByRole('button', { name: 'I’m dropping Gym' }),
        ).toBeTruthy();
        expect(tab('subscription').textContent).toBe('Subscriptions · 1');
        expect(tab('fixed').textContent).toBe('Fixed (charges) · 0');

        fireEvent.pointerDown(
            within(gym).getByRole('button', { name: 'More for Gym' }),
            { button: 0, ctrlKey: false },
        );

        expect(
            (await screen.findAllByRole('menuitem')).map(
                (item) => item.textContent,
            ),
        ).toEqual(['Move to Subscriptions', 'Move to Fixed']);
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

    it('offers no drop for a charge the user moved to fixed', () => {
        renderPanel(
            data([charge({ key: 'Rent', canDrop: true, kind: 'fixed' })]),
        );

        expect(
            within(rowOf('Rent')).queryByRole('button', {
                name: /I’m dropping/,
            }),
        ).toBe(null);
        expect(
            within(rowOf('Rent')).getByRole('button', { name: 'Keep Rent' }),
        ).toBeTruthy();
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
                hasForecast
            />,
        );

        expect(rows()).toHaveLength(5);
        expect(rowOf('Spotify').dataset.highlighted).toBe('true');
        expect(rowOf('Loan').dataset.highlighted).toBeUndefined();
    });

    it('is a bottom drawer on the phone', () => {
        mobile.value = true;
        renderPanel(data(charges));

        expect(document.querySelector('[data-slot="drawer-content"]')).not.toBe(
            null,
        );
        expect(rows()).toHaveLength(5);
    });
});
