import { useCategorizeTransactions } from '@/hooks/use-categorize-transactions';
import {
    dismissAutomatizeToast,
    showAutomatizeToast,
} from '@/lib/automatize-toast';
import {
    onCategorized,
    onManualCategorization,
} from '@/lib/manual-categorization';
import { transactionSyncService } from '@/services/transaction-sync';
import type { Category } from '@/types/category';
import type { Transaction } from '@/types/transaction';
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('@/services/transaction-sync', () => ({
    transactionSyncService: { update: vi.fn() },
}));
vi.mock('@/lib/automatize-toast', () => ({
    dismissAutomatizeToast: vi.fn(),
    showAutomatizeToast: vi.fn(),
}));

const isMobileViewport = vi.hoisted(() => vi.fn(() => false));
vi.mock('@/hooks/use-mobile', () => ({ isMobileViewport }));

const CATEGORY = { id: 'food', name: 'Food' } as Category;
const TRANSACTIONS = ['a', 'b', 'c'].map(
    (id) =>
        ({
            id,
            account_id: 'account',
            description: id,
            transaction_date: '2026-05-22',
        }) as unknown as Transaction,
);
const OPTIONS = {
    categories: [CATEGORY],
    accounts: [],
    banks: [],
    transactions: TRANSACTIONS,
};

function setup(
    options: {
        recycleSkipped?: boolean;
        source?: 'categorize_flow' | 'onboarding';
    } = {},
) {
    const view = renderHook(() =>
        useCategorizeTransactions({ ...OPTIONS, ...options }),
    );
    const seen = () => [
        view.result.current.animationState,
        view.result.current.currentIndex,
    ];
    return { ...view, seen };
}

const advance = (ms: number) => act(() => vi.advanceTimersByTime(ms));

describe('useCategorizeTransactions animation', () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.mocked(transactionSyncService.update).mockResolvedValue(
            undefined as never,
        );
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.clearAllMocks();
        localStorage.clear();
    });

    it('categorizes: exiting, success at 300, entering the next at 700, idle at 1000', async () => {
        const { result, seen } = setup();
        act(() => result.current.setSearchValue('fo'));
        await act(() => result.current.handleCategorySelect(CATEGORY));

        expect(seen()).toEqual(['exiting', 0]);
        advance(299);
        expect(seen()).toEqual(['exiting', 0]);
        advance(1);
        expect(seen()).toEqual(['success', 0]);
        advance(399);
        expect(seen()).toEqual(['success', 0]);
        expect(result.current.searchValue).toBe('fo');
        advance(1);
        expect(seen()).toEqual(['entering', 1]);
        expect(result.current.searchValue).toBe('');
        advance(299);
        expect(seen()).toEqual(['entering', 1]);
        expect(result.current.lastSelectedCategory).toBe(CATEGORY);
        advance(1);
        expect(seen()).toEqual(['idle', 1]);
        expect(result.current.lastSelectedCategory).toBeNull();
    });

    it('announces the category without counting it towards the second offer', async () => {
        const announced = vi.fn();
        const counted = vi.fn();
        const stops = [
            onCategorized(announced),
            onManualCategorization(counted),
        ];
        const { result } = setup();

        await act(() => result.current.handleCategorySelect(CATEGORY));
        stops.forEach((stop) => stop());

        expect(announced).toHaveBeenCalledTimes(1);
        expect(counted).not.toHaveBeenCalled();
    });

    it('skips and goes back: exiting, entering at 300, idle at 600', () => {
        const { result, seen } = setup();

        act(() => result.current.handleSkip());
        advance(299);
        expect(seen()).toEqual(['exiting', 0]);
        advance(1);
        expect(seen()).toEqual(['entering', 1]);
        advance(299);
        expect(seen()).toEqual(['entering', 1]);
        advance(1);
        expect(seen()).toEqual(['idle', 1]);

        act(() => result.current.handlePrevious());
        advance(299);
        expect(seen()).toEqual(['exiting', 1]);
        advance(1);
        expect(seen()).toEqual(['entering', 0]);
        advance(300);
        expect(seen()).toEqual(['idle', 0]);
    });

    it('sends a skipped movement to the back of the queue when recycling', () => {
        const { result, seen } = setup({ recycleSkipped: true });

        act(() => result.current.handleSkip());
        advance(300);

        expect(seen()).toEqual(['entering', 0]);
        expect(
            result.current.uncategorizedTransactions.map(({ id }) => id),
        ).toEqual(['b', 'c', 'a']);
    });

    it.each([0, 300, 700])(
        'leaves no timer behind when unmounted %dms into the animation',
        async (elapsed) => {
            const { result, unmount } = setup();
            await act(() => result.current.handleCategorySelect(CATEGORY));
            advance(elapsed);
            expect(vi.getTimerCount()).toBe(1);

            unmount();

            expect(vi.getTimerCount()).toBe(0);
        },
    );

    it('starts no timer and shows no toast when the save lands after unmounting', async () => {
        let saved = () => {};
        vi.mocked(transactionSyncService.update).mockReturnValue(
            new Promise<void>((resolve) => {
                saved = resolve;
            }) as never,
        );
        const { result, unmount } = setup();
        let selecting = Promise.resolve();
        act(() => {
            selecting = result.current.handleCategorySelect(CATEGORY);
        });

        unmount();
        saved();
        await selecting;

        expect(vi.getTimerCount()).toBe(0);
        expect(showAutomatizeToast).not.toHaveBeenCalled();
    });

    it.each([
        { mobile: true, source: 'categorize_flow', position: 'top-center' },
        { mobile: false, source: 'categorize_flow', position: undefined },
        { mobile: true, source: 'onboarding', position: undefined },
    ] as const)(
        'confirms at $position in $source (mobile: $mobile)',
        async ({ mobile, source, position }) => {
            isMobileViewport.mockReturnValue(mobile);
            const { result } = setup({ source });

            await act(() => result.current.handleCategorySelect(CATEGORY));

            expect(showAutomatizeToast).toHaveBeenCalledWith(
                expect.objectContaining({ source, position }),
            );
        },
    );

    it('takes its confirmation with it when it goes', async () => {
        const { result, unmount } = setup();
        await act(() => result.current.handleCategorySelect(CATEGORY));
        expect(showAutomatizeToast).toHaveBeenCalledOnce();
        vi.mocked(dismissAutomatizeToast).mockClear();

        unmount();

        expect(dismissAutomatizeToast).toHaveBeenCalledOnce();
    });
});

// Saving or applying a rule sends the page's transactions again, without the
// ones that have a category by now.
describe('useCategorizeTransactions when the transactions are refreshed', () => {
    beforeEach(() => {
        vi.useFakeTimers();
        vi.mocked(transactionSyncService.update).mockResolvedValue(
            undefined as never,
        );
    });

    afterEach(() => {
        vi.useRealTimers();
        vi.clearAllMocks();
        localStorage.clear();
    });

    function setupWithRefresh() {
        const view = renderHook(
            ({ transactions }) =>
                useCategorizeTransactions({
                    ...OPTIONS,
                    transactions,
                    recycleSkipped: true,
                }),
            { initialProps: { transactions: TRANSACTIONS } },
        );
        const refresh = (...ids: string[]) =>
            view.rerender({
                transactions: TRANSACTIONS.filter(({ id }) => ids.includes(id)),
            });
        const queue = () =>
            view.result.current.uncategorizedTransactions.map(({ id }) => id);
        return { ...view, refresh, queue };
    }

    it('goes on with the same transaction and keeps the skipped one last', async () => {
        const { result, refresh, queue } = setupWithRefresh();
        act(() => result.current.handleSkip());
        advance(600);
        await act(() => result.current.handleCategorySelect(CATEGORY));
        advance(1000);
        expect(result.current.currentTransaction?.id).toBe('c');

        refresh('a', 'c');

        expect(queue()).toEqual(['b', 'c', 'a']);
        expect(result.current.currentTransaction?.id).toBe('c');
    });

    it('drops what a rule filed from the ones still ahead', async () => {
        const { result, refresh, queue } = setupWithRefresh();
        await act(() => result.current.handleCategorySelect(CATEGORY));
        advance(1000);

        refresh('c');

        expect(queue()).toEqual(['a', 'c']);
        expect(result.current.currentTransaction?.id).toBe('c');
    });

    it('does not skip one when it arrives mid-animation', async () => {
        const { result, refresh } = setupWithRefresh();
        await act(() => result.current.handleCategorySelect(CATEGORY));

        refresh('b', 'c');
        advance(1000);

        expect(result.current.currentTransaction?.id).toBe('b');
    });
});
