import { pricingFixture as pricing } from '@/lib/pricing-fixture';
import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
} from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({ isPrivacyModeEnabled: false }),
}));

type Backlog = {
    count: number;
    recent: {
        id: string;
        description: string;
        amount: number;
        currency_code: string;
    }[];
};

const mocks = vi.hoisted(() => ({
    captureEvent: vi.fn(),
    post: vi.fn(() => Promise.resolve({})),
    get: vi.fn(),
    showSecondOffer: { current: true },
    latam: { current: false },
    discount: {
        current: null as null | { percentOff: number; months: number },
    },
    backlog: { current: { count: 0, recent: [] } as Backlog },
}));

vi.mock('@/lib/posthog', () => ({ captureEvent: mocks.captureEvent }));

vi.mock('axios', () => ({ default: { post: mocks.post, get: mocks.get } }));

vi.mock('@inertiajs/react', () => ({
    usePage: () => ({
        props: {
            showSecondOffer: mocks.showSecondOffer.current,
            pricing: {
                ...pricing,
                secondOfferDiscount: mocks.discount.current,
                ...(mocks.latam.current
                    ? {
                          latam: {
                              plans: pricing.plans,
                              timezones: null,
                          },
                          offeredTier: 'latam',
                      }
                    : {}),
            },
            auth: { user: { id: 'user-1' } },
            locale: 'en',
        },
    }),
}));

/**
 * What the transactions page does with the offer: the hook, and the row in
 * the table's top row once it has a backlog. Fresh modules each time: the hook
 * latches itself once per page load at module level.
 */
async function renderPage() {
    vi.resetModules();
    const { useSecondOffer } = await import('@/hooks/use-second-offer');
    const { SecondOfferRow } = await import('./second-offer-row');
    const { recordManualCategorization } =
        await import('@/lib/manual-categorization');

    function Page() {
        const offer = useSecondOffer();

        return offer ? <SecondOfferRow offer={offer} /> : <p>no offer</p>;
    }

    return { ...render(<Page />), Page, recordManualCategorization };
}

const ROW_TEXT = '214 uncategorized · AI sorts them in a minute';

const SHOWN_PROPERTIES = {
    placement: 'transactions_row',
    trigger: 'manual_categorization',
    uncategorized_count: 214,
    price_tier: 'standard',
    discount_percent: null,
};

async function categorizeByHand(
    record: (count?: number) => void,
    count: number,
): Promise<void> {
    await act(async () => {
        record(count);
    });
}

describe('SecondOfferRow', () => {
    beforeEach(() => {
        vi.clearAllMocks();
        window.localStorage.clear();
        window.sessionStorage.clear();
        mocks.showSecondOffer.current = true;
        mocks.latam.current = false;
        mocks.discount.current = null;
        mocks.backlog.current = {
            count: 214,
            recent: [
                {
                    id: 't1',
                    description: 'MERCADONA VALENCIA',
                    amount: -4820,
                    currency_code: 'EUR',
                },
                {
                    id: 't2',
                    description: 'NETFLIX.COM',
                    amount: -1399,
                    currency_code: 'EUR',
                },
                {
                    id: 't3',
                    description: 'REPSOL E.S. 2281',
                    amount: -6105,
                    currency_code: 'EUR',
                },
            ],
        };
        mocks.get.mockImplementation(() =>
            Promise.resolve({ data: mocks.backlog.current }),
        );
    });

    it('waits for five transactions categorized by hand', async () => {
        const { recordManualCategorization } = await renderPage();

        await categorizeByHand(recordManualCategorization, 4);

        expect(screen.getByText('no offer')).toBeInTheDocument();
        expect(mocks.get).not.toHaveBeenCalled();
        expect(mocks.post).not.toHaveBeenCalled();
        expect(mocks.captureEvent).not.toHaveBeenCalled();
    });

    it('appears on the fifth, records it as shown and tracks it', async () => {
        const { recordManualCategorization } = await renderPage();

        await categorizeByHand(recordManualCategorization, 4);
        await categorizeByHand(recordManualCategorization, 1);

        expect(await screen.findByText(ROW_TEXT)).toBeInTheDocument();
        expect(mocks.get).toHaveBeenCalledWith(
            '/subscribe/second-offer/backlog',
            expect.anything(),
        );
        expect(mocks.post).toHaveBeenCalledTimes(1);
        expect(mocks.post).toHaveBeenCalledWith(
            '/subscribe/second-offer/shown',
        );
        expect(mocks.captureEvent).toHaveBeenCalledWith(
            'second_offer_shown',
            SHOWN_PROPERTIES,
        );
        // It never opens a dialog by itself.
        expect(
            screen.queryByText('214 of your transactions need a category'),
        ).toBeNull();
    });

    it('counts a bulk categorization once per transaction', async () => {
        const { recordManualCategorization } = await renderPage();

        await categorizeByHand(recordManualCategorization, 12);

        expect(await screen.findByText(ROW_TEXT)).toBeInTheDocument();
    });

    it('counts what was categorized earlier in the session, on another page', async () => {
        window.sessionStorage.setItem('manual-categorizations-owner', 'user-1');
        window.sessionStorage.setItem('manual-categorizations', '7');

        await renderPage();

        expect(await screen.findByText(ROW_TEXT)).toBeInTheDocument();
    });

    it('opens the upgrade dialog with the backlog on its button, attributed to the second offer', async () => {
        const { recordManualCategorization } = await renderPage();
        await categorizeByHand(recordManualCategorization, 5);

        fireEvent.click(
            await screen.findByRole('button', { name: 'Sort them with AI' }),
        );

        expect(mocks.captureEvent).toHaveBeenCalledWith(
            'second_offer_clicked',
            SHOWN_PROPERTIES,
        );
        expect(
            screen.getByText('214 of your transactions need a category'),
        ).toBeInTheDocument();
        expect(
            screen
                .getByRole('link', { name: 'Sort them — free for 14 days' })
                .getAttribute('href'),
        ).toContain('source=second_offer');

        expect(screen.getByText('Waiting for a category')).toBeInTheDocument();
        expect(screen.getByText('MERCADONA VALENCIA')).toBeInTheDocument();
        expect(screen.getByText('-€48.20')).toBeInTheDocument();
        expect(screen.getAllByText('Needs a category')).toHaveLength(3);
        // No AI ran yet: nothing is guessed for them.
        expect(screen.queryByText(/Groceries|Subscriptions/)).toBeNull();
        expect(
            screen.getByText('What leaves your account'),
        ).toBeInTheDocument();
    });

    it('goes away on its close button and tracks the dismissal', async () => {
        const { recordManualCategorization } = await renderPage();
        await categorizeByHand(recordManualCategorization, 5);

        fireEvent.click(await screen.findByRole('button', { name: 'Dismiss' }));

        expect(screen.queryByText(ROW_TEXT)).toBeNull();
        expect(mocks.captureEvent).toHaveBeenCalledWith(
            'second_offer_dismissed',
            SHOWN_PROPERTIES,
        );
    });

    it('stays as it appeared once the next visit no longer offers it', async () => {
        const { recordManualCategorization, rerender, Page } =
            await renderPage();
        await categorizeByHand(recordManualCategorization, 5);
        await screen.findByText(ROW_TEXT);

        // The "shown" stamp makes the user ineligible.
        mocks.showSecondOffer.current = false;
        rerender(<Page />);

        expect(screen.getByText(ROW_TEXT)).toBeInTheDocument();
    });

    it('speaks of a single movement in the singular', async () => {
        mocks.backlog.current = {
            count: 1,
            recent: mocks.backlog.current.recent.slice(0, 1),
        };
        const { recordManualCategorization } = await renderPage();
        await categorizeByHand(recordManualCategorization, 5);

        expect(
            await screen.findByText(
                '1 uncategorized · AI sorts it in a minute',
            ),
        ).toBeInTheDocument();
        expect(
            screen.getByRole('button', { name: 'Sort it with AI' }),
        ).toBeInTheDocument();
    });

    it('does not count what another account categorized in this tab', async () => {
        window.sessionStorage.setItem(
            'manual-categorizations-owner',
            'someone-else',
        );
        window.sessionStorage.setItem('manual-categorizations', '7');
        const { recordManualCategorization } = await renderPage();

        await categorizeByHand(recordManualCategorization, 1);

        expect(screen.getByText('no offer')).toBeInTheDocument();
        expect(mocks.get).not.toHaveBeenCalled();
    });

    it('spends nothing when the page is left before the backlog arrives', async () => {
        let answer: (value: { data: Backlog }) => void = () => {};
        mocks.get.mockImplementationOnce(
            () => new Promise((resolve) => (answer = resolve)),
        );
        const { recordManualCategorization, unmount } = await renderPage();
        await categorizeByHand(recordManualCategorization, 5);

        unmount();
        await act(async () => answer({ data: mocks.backlog.current }));

        expect(mocks.post).not.toHaveBeenCalled();
        expect(mocks.captureEvent).not.toHaveBeenCalled();
        expect(window.localStorage.getItem('second-offer-shown')).toBeNull();
        // The request was told to stop.
        const [, options] = mocks.get.mock.calls[0] as unknown as [
            string,
            { signal: AbortSignal },
        ];
        expect(options.signal.aborted).toBe(true);
    });

    it('keeps its one chance when nothing is left to sort', async () => {
        mocks.backlog.current = { count: 0, recent: [] };
        const { recordManualCategorization } = await renderPage();
        await categorizeByHand(recordManualCategorization, 5);

        await waitFor(() => expect(mocks.get).toHaveBeenCalled());
        expect(screen.getByText('no offer')).toBeInTheDocument();
        expect(mocks.post).not.toHaveBeenCalled();
        expect(mocks.captureEvent).not.toHaveBeenCalled();
    });

    it('never appears for a user the server does not offer it to', async () => {
        mocks.showSecondOffer.current = false;
        const { recordManualCategorization } = await renderPage();
        await categorizeByHand(recordManualCategorization, 10);

        expect(screen.getByText('no offer')).toBeInTheDocument();
        expect(mocks.get).not.toHaveBeenCalled();
        expect(mocks.post).not.toHaveBeenCalled();
    });

    it('does not appear again on a later page load whose stamp never landed, and sends the stamp again', async () => {
        mocks.post.mockRejectedValueOnce(new Error('Network Error'));
        const first = await renderPage();
        await categorizeByHand(first.recordManualCategorization, 5);
        await screen.findByText(ROW_TEXT);
        first.unmount();
        vi.clearAllMocks();

        // A fresh page load: the server still offers it.
        await renderPage();

        expect(screen.getByText('no offer')).toBeInTheDocument();
        expect(mocks.get).not.toHaveBeenCalled();
        expect(mocks.captureEvent).not.toHaveBeenCalled();
        expect(mocks.post).toHaveBeenCalledWith(
            '/subscribe/second-offer/shown',
        );
    });

    it('still appears when only another account on this browser has seen it', async () => {
        window.localStorage.setItem(
            'second-offer-shown',
            'someone-else:2026-11-20T10:00:00.000Z',
        );
        const { recordManualCategorization } = await renderPage();
        await categorizeByHand(recordManualCategorization, 5);

        expect(await screen.findByText(ROW_TEXT)).toBeInTheDocument();
    });

    describe('with a first-period discount', () => {
        beforeEach(() => {
            mocks.discount.current = { percentOff: 30, months: 3 };
        });

        it('tracks it and quotes it in the dialog', async () => {
            const { recordManualCategorization } = await renderPage();
            await categorizeByHand(recordManualCategorization, 5);

            fireEvent.click(
                await screen.findByRole('button', {
                    name: 'Sort them with AI',
                }),
            );

            expect(mocks.captureEvent).toHaveBeenCalledWith(
                'second_offer_shown',
                { ...SHOWN_PROPERTIES, discount_percent: 30 },
            );
            expect(
                screen.getByRole('link', {
                    name: 'Sort them — 30% off your first year',
                }),
            ).toBeInTheDocument();
        });

        it('quotes no discount on the latam price', async () => {
            mocks.latam.current = true;
            const { recordManualCategorization } = await renderPage();
            await categorizeByHand(recordManualCategorization, 5);
            await screen.findByText(ROW_TEXT);

            expect(mocks.captureEvent).toHaveBeenCalledWith(
                'second_offer_shown',
                {
                    ...SHOWN_PROPERTIES,
                    price_tier: 'latam',
                    discount_percent: null,
                },
            );
        });
    });
});
