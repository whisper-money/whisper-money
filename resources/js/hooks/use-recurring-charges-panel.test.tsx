import {
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
} from '@/types/forecast';
import { type ServerTransaction } from '@/types/transaction';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { useRecurringChargesPanel } from './use-recurring-charges-panel';

const router = vi.hoisted(() => ({ post: vi.fn() }));

vi.mock('@inertiajs/react', () => ({ router }));

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en' }));

vi.mock('@/hooks/use-format-amount', () => ({
    useFormatAmount: () => ({
        formatAmount: (amount: number, currency: string) =>
            `${currency} ${amount / 100}`,
    }),
}));

const spotify: ForecastRecurringCharge = {
    key: 'spotify',
    name: 'Spotify',
    accountId: 'checking',
    accountName: 'Checking',
    currencyCode: 'EUR',
    frequency: 'monthly',
    amount: 1199,
    monthly: 1199,
    yearly: 14388,
    lastChargedOn: '2026-11-24',
    nextChargeOn: '2099-12-24',
    transactionIds: ['tx-1', 'tx-2'],
    kind: 'subscription',
    kindSource: 'user',
    isNew: false,
    changedConcept: null,
};

function transaction(id: string): ServerTransaction {
    return { id } as ServerTransaction;
}

/**
 * Renders the mark of each transaction, with the panel's state on a probe
 * and buttons to open it from the header or close it.
 */
function renderMarks(
    ids: string[],
    charges: ForecastRecurringCharge[] | null = [spotify],
) {
    const onRowClick = vi.fn();

    function Rows() {
        const panel = useRecurringChargesPanel(
            charges
                ? {
                      charges,
                      totals: [],
                      unreviewedCount: 1,
                      dismissed: [],
                      suggestions: [],
                  }
                : undefined,
        );

        return (
            <>
                <div
                    data-testid="panel"
                    data-header-count={panel.headerButton.unreviewedCount}
                    data-open={String(panel.open)}
                    data-highlighted={panel.highlightedKey ?? ''}
                />
                <button type="button" onClick={panel.headerButton.onOpen}>
                    Open panel
                </button>
                <button type="button" onClick={() => panel.onOpenChange(false)}>
                    Close panel
                </button>
                <ul>
                    {ids.map((id) => (
                        <li
                            key={id}
                            data-testid={`row-${id}`}
                            onClick={onRowClick}
                        >
                            {panel.markOf(transaction(id))}
                        </li>
                    ))}
                </ul>
            </>
        );
    }

    render(<Rows />);

    return { onRowClick };
}

function panel(): DOMStringMap {
    return screen.getByTestId('panel').dataset;
}

describe('useRecurringChargesPanel', () => {
    it('keeps the same mark function when the charges arrive and change no mark', () => {
        const props = (
            charges: ForecastRecurringCharge[] | undefined,
        ): ForecastRecurringCharges | undefined =>
            charges
                ? {
                      charges,
                      totals: [],
                      unreviewedCount: 0,
                      dismissed: [],
                      suggestions: [],
                  }
                : undefined;
        const marks: unknown[] = [];

        function Probe({
            charges,
        }: {
            charges: ForecastRecurringCharges | undefined;
        }) {
            marks.push(useRecurringChargesPanel(charges).markOf);

            return null;
        }

        const { rerender } = render(<Probe charges={props(undefined)} />);
        rerender(<Probe charges={props([])} />);
        rerender(<Probe charges={props([{ ...spotify }])} />);
        rerender(<Probe charges={props([{ ...spotify }])} />);

        expect(marks[1]).toBe(marks[0]);
        expect(marks[2]).not.toBe(marks[1]);
        expect(marks[3]).toBe(marks[2]);
    });

    it('marks only the rows a charge was detected from', () => {
        renderMarks(['tx-1', 'tx-2', 'tx-other']);

        expect(
            screen
                .getAllByTestId('recurring-charge-mark')
                .map((mark) => mark.closest('li')?.dataset.testid),
        ).toEqual(['row-tx-1', 'row-tx-2']);
    });

    it('marks nothing while the charges load', () => {
        renderMarks(['tx-1'], null);

        expect(screen.queryByTestId('recurring-charge-mark')).toBe(null);
    });

    it('names the charge on the mark and in its tooltip', async () => {
        renderMarks(['tx-1']);

        const mark = screen.getByTestId('recurring-charge-mark');

        expect(mark.tagName).toBe('BUTTON');
        expect(mark.getAttribute('aria-label')).toBe(
            'Recurring charge · monthly, ≈ EUR 11.99 a month · next on Dec 24. See it in Recurring',
        );

        await act(async () => {
            fireEvent.focus(mark);
        });

        const tooltip = screen.getByRole('tooltip');

        expect(tooltip.textContent).toContain('Recurring charge · monthly');
        expect(tooltip.textContent).toContain(
            '≈ EUR 11.99 a month · next on Dec 24',
        );
        expect(tooltip.textContent).toContain('Click to see it in Recurring');
    });

    it('says a late charge was expected, not that it is next', () => {
        renderMarks(['tx-1'], [{ ...spotify, nextChargeOn: '2020-01-05' }]);

        expect(
            screen
                .getByTestId('recurring-charge-mark')
                .getAttribute('aria-label'),
        ).toContain('expected on Jan 5');
    });

    it('opens the panel on the charge, without opening the row', () => {
        const { onRowClick } = renderMarks(['tx-1']);

        expect(panel().open).toBe('false');

        fireEvent.click(screen.getByTestId('recurring-charge-mark'));

        expect(panel().open).toBe('true');
        expect(panel().highlighted).toBe('spotify');
        expect(onRowClick).not.toHaveBeenCalled();
    });

    it('opens on nothing in particular from the header button', () => {
        renderMarks(['tx-1']);

        fireEvent.click(screen.getByTestId('recurring-charge-mark'));
        fireEvent.click(screen.getByRole('button', { name: 'Close panel' }));
        fireEvent.click(screen.getByRole('button', { name: 'Open panel' }));

        expect(panel().open).toBe('true');
        expect(panel().highlighted).toBe('');
    });

    it('hands the header the count of charges left to review', () => {
        renderMarks(['tx-1']);

        expect(panel().headerCount).toBe('1');
    });

    describe('new charges', () => {
        beforeEach(() => router.post.mockReset());

        const netflix: ForecastRecurringCharge = {
            ...spotify,
            key: 'netflix',
            name: 'Netflix',
            isNew: true,
        };

        function charges(
            list: ForecastRecurringCharge[],
        ): ForecastRecurringCharges {
            return {
                charges: list,
                totals: [],
                unreviewedCount: 0,
                dismissed: [],
                suggestions: [],
            };
        }

        function Probe({
            data,
        }: {
            data: ForecastRecurringCharges | undefined;
        }) {
            const panel = useRecurringChargesPanel(data);

            return (
                <>
                    <div
                        data-testid="panel"
                        data-new={
                            panel.newKeys === null
                                ? 'none'
                                : [...panel.newKeys].join(',')
                        }
                    />
                    <button type="button" onClick={panel.headerButton.onOpen}>
                        Open panel
                    </button>
                    <button
                        type="button"
                        onClick={() => panel.onOpenChange(false)}
                    >
                        Close panel
                    </button>
                </>
            );
        }

        it('marks the new charges seen once, on opening, and reloads only the charges', () => {
            const view = render(<Probe data={charges([spotify, netflix])} />);

            expect(router.post).not.toHaveBeenCalled();
            expect(panel().new).toBe('none');

            fireEvent.click(screen.getByRole('button', { name: 'Open panel' }));

            expect(router.post).toHaveBeenCalledTimes(1);
            const [url, data, options] = router.post.mock.calls[0];
            expect(url).toBe('/forecast/recurring-charges/views');
            expect(data).toEqual({ keys: ['netflix'] });
            expect(options).toMatchObject({
                only: ['recurringCharges'],
                async: true,
            });

            // The reload says they are seen now: the dots stay while it is open.
            view.rerender(
                <Probe
                    data={charges([spotify, { ...netflix, isNew: false }])}
                />,
            );

            expect(panel().new).toBe('netflix');
            expect(router.post).toHaveBeenCalledTimes(1);
        });

        it('keeps the dots through the closing, captures again on the next opening, and sends nothing when nothing is new', () => {
            const view = render(<Probe data={charges([netflix])} />);

            fireEvent.click(screen.getByRole('button', { name: 'Open panel' }));
            view.rerender(
                <Probe data={charges([{ ...netflix, isNew: false }])} />,
            );
            fireEvent.click(
                screen.getByRole('button', { name: 'Close panel' }),
            );

            expect(panel().new).toBe('netflix');

            fireEvent.click(screen.getByRole('button', { name: 'Open panel' }));

            expect(panel().new).toBe('');
            expect(router.post).toHaveBeenCalledTimes(1);
        });

        it('waits for the charges when it opens before they come', () => {
            const view = render(<Probe data={undefined} />);

            fireEvent.click(screen.getByRole('button', { name: 'Open panel' }));

            expect(router.post).not.toHaveBeenCalled();

            view.rerender(<Probe data={charges([netflix])} />);

            expect(panel().new).toBe('netflix');
            expect(router.post).toHaveBeenCalledTimes(1);
        });
    });
});
