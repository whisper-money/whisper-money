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

const fixed = { kind: 'fixed' } as const;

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
    onOpenCharge?: (charge: ForecastRecurringCharge) => void,
) {
    return render(
        <RecurringChargesPanel
            open
            onOpenChange={() => {}}
            recurringCharges={recurringCharges}
            highlightedKey={highlightedKey}
            onOpenCharge={onOpenCharge}
        />,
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

    it('opens a charge from its row, its pills apart from it', () => {
        const onOpenCharge = vi.fn();
        renderPanel(
            data([charge({ key: 'Gym', kind: null, kindSource: null })]),
            null,
            onOpenCharge,
        );

        const open = within(rowOf('Gym')).getByRole('button', {
            name: /^Gym/,
        });

        expect(
            within(open).queryByRole('button', { name: 'Fixed (charge)' }),
        ).toBe(null);
        fireEvent.click(open);
        expect(onOpenCharge).toHaveBeenCalledWith(
            expect.objectContaining({ key: 'Gym' }),
        );

        fireEvent.click(
            within(rowOf('Gym')).getByRole('button', {
                name: 'Fixed (charge)',
            }),
        );
        expect(onOpenCharge).toHaveBeenCalledTimes(1);
    });

    it('draws rows that open nothing as plain rows', () => {
        renderPanel(data([charge({ key: 'Spotify' })]));

        expect(within(rowOf('Spotify')).queryByRole('button')).toBe(null);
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
