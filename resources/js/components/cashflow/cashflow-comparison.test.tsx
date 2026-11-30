import { type BreakdownItem } from '@/hooks/use-cashflow-data';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import type React from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { CashflowComparison } from './cashflow-comparison';
import { IsolatedCategoryAnswer } from './isolated-category-answer';

vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({ isPrivacyModeEnabled: false }),
}));

vi.mock('@/components/ui/amount-display', () => ({
    AmountDisplay: ({ amountInCents }: { amountInCents: number }) => (
        <span>{amountInCents}</span>
    ),
}));

vi.mock('@/actions/App/Http/Controllers/TransactionController', () => ({
    index: ({ query }: { query: Record<string, string> }) => ({
        url: `/transactions?${new URLSearchParams(query).toString()}`,
    }),
}));

vi.mock('@inertiajs/react', () => ({
    Link: ({ children, href }: { children: React.ReactNode; href: string }) => (
        <a href={href}>{children}</a>
    ),
    usePage: () => ({
        props: {
            locale: 'en',
            categories: [
                { id: 'food', parent_id: null },
                { id: 'restaurants', parent_id: 'food' },
            ],
        },
    }),
}));

const range = {
    from: new Date('2026-09-01T00:00:00'),
    to: new Date('2026-11-30T00:00:00'),
};

function row(
    id: string,
    name: string,
    amount: number,
    previous: number,
    extra: Partial<BreakdownItem> = {},
): BreakdownItem {
    return {
        category: { id, name, icon: 'Tag', color: 'gray' } as never,
        category_id: id,
        amount,
        percentage: 0,
        previous_amount: previous,
        ...extra,
    };
}

function respondWith(rows: BreakdownItem[]) {
    const fetchMock = vi.fn().mockResolvedValue({
        ok: true,
        status: 200,
        json: async () => ({
            data: rows,
            total: 0,
            previous_total: 0,
            previous_period: { from: '2026-06-01', to: '2026-08-31' },
        }),
    });
    vi.stubGlobal('fetch', fetchMock);

    return fetchMock;
}

const summary = {
    current: {
        income: 1643100,
        expense: 1387200,
        net: 255900,
        savings_rate: 0,
        savings: 0,
        investments: 0,
    },
    previous: {
        income: 1612000,
        expense: 1260400,
        net: 351600,
        savings_rate: 0,
        savings: 0,
        investments: 0,
    },
};

function renderComparison(
    props: Partial<React.ComponentProps<typeof CashflowComparison>> = {},
) {
    return render(
        <CashflowComparison
            range={range}
            rangeLabel="Sep 1, 2026 – Nov 30, 2026"
            previousLabel="Jun 1, 2026 – Aug 31, 2026"
            summary={summary}
            summaryLoading={false}
            currency="USD"
            isolatedCategoryId={null}
            onIsolate={() => undefined}
            {...props}
        />,
    );
}

describe('CashflowComparison', () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('compares income, expenses and net with the previous period', async () => {
        respondWith([]);
        renderComparison();

        expect(
            await screen.findByText('No expenses in either period'),
        ).toBeInTheDocument();

        expect(
            screen.getAllByText(/vs .* in Jun 1, 2026 – Aug 31, 2026/),
        ).toHaveLength(3);
    });

    it('asks for every category of either period and shows both side by side', async () => {
        const fetchMock = respondWith([
            row('home', 'Home', 594000, 594000),
            row('transport', 'Transport', 0, 131000),
        ]);
        renderComparison();

        expect(await screen.findByText('Transport')).toBeInTheDocument();
        expect(fetchMock.mock.calls[0][0]).toContain('compare=1');
        expect(screen.getByText('No change')).toBeInTheDocument();
        expect(screen.getByText('-131000')).toBeInTheDocument();
    });

    it('isolates the category a row names, and lets it go again', async () => {
        respondWith([row('restaurants', 'Restaurants', 128400, 96200)]);
        const onIsolate = vi.fn();
        const { rerender } = renderComparison({ onIsolate });

        fireEvent.click(
            await screen.findByRole('button', { name: 'Restaurants' }),
        );
        expect(onIsolate).toHaveBeenCalledWith('restaurants');

        rerender(
            <CashflowComparison
                range={range}
                rangeLabel="Sep 1, 2026 – Nov 30, 2026"
                previousLabel="Jun 1, 2026 – Aug 31, 2026"
                summary={summary}
                summaryLoading={false}
                currency="USD"
                isolatedCategoryId="restaurants"
                onIsolate={onIsolate}
            />,
        );

        await waitFor(() =>
            expect(screen.getByText('Isolated')).toBeInTheDocument(),
        );
        fireEvent.click(screen.getByRole('button', { name: 'Restaurants' }));
        expect(onIsolate).toHaveBeenLastCalledWith(null);
    });
});

describe('CashflowComparison on a shared link', () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('opens the parent of the isolated category so its row shows', async () => {
        const fetchMock = vi.fn().mockImplementation(async (url: string) => ({
            ok: true,
            status: 200,
            json: async () => ({
                data: url.includes('parent=food')
                    ? [row('restaurants', 'Restaurants', 128400, 96200)]
                    : [
                          row('food', 'Food & dining', 291200, 248800, {
                              has_children: true,
                          }),
                      ],
                total: 0,
                previous_total: 0,
                previous_period: { from: '2026-06-01', to: '2026-08-31' },
            }),
        }));
        vi.stubGlobal('fetch', fetchMock);

        renderComparison({ isolatedCategoryId: 'restaurants' });

        expect(await screen.findByText('Isolated')).toBeInTheDocument();
        expect(
            screen.getByRole('button', { name: 'Hide subcategories' }),
        ).toBeInTheDocument();
    });
});

describe('IsolatedCategoryAnswer', () => {
    const comparison = {
        category_id: 'restaurants',
        name: 'Restaurants',
        amount: 128400,
        previous_amount: 96200,
        transactions_count: 41,
        previous_period: { from: '2026-06-01', to: '2026-08-31' },
    };

    it('answers in one line, with the way to its transactions', () => {
        render(
            <IsolatedCategoryAnswer
                comparison={comparison}
                loading={false}
                hasError={false}
                range={range}
                rangeLabel="Sep 1, 2026 – Nov 30, 2026"
                currency="USD"
                onClear={() => undefined}
            />,
        );

        expect(
            screen.getByText(
                '$1,284 in these 3 months, $322 more than the 3 months before (+33%). 41 transactions.',
            ),
        ).toBeInTheDocument();
        expect(
            screen
                .getByRole('link', { name: 'See the 41 transactions' })
                .getAttribute('href'),
        ).toBe(
            '/transactions?category_ids=restaurants&date_from=2026-09-01&date_to=2026-11-30',
        );
    });

    it('says when there was nothing before to compare with', () => {
        render(
            <IsolatedCategoryAnswer
                comparison={{
                    ...comparison,
                    previous_amount: 0,
                    transactions_count: 1,
                }}
                loading={false}
                hasError={false}
                range={range}
                rangeLabel="Sep 1, 2026 – Nov 30, 2026"
                currency="USD"
                onClear={() => undefined}
            />,
        );

        expect(
            screen.getByText(
                '$1,284 in these 3 months, none in the 3 months before. One transaction.',
            ),
        ).toBeInTheDocument();
    });
});
