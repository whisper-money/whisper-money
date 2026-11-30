import { type CashflowUrlState } from '@/lib/cashflow-view';
import { renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({ replace: vi.fn() }));

vi.mock('@inertiajs/react', () => ({
    router: { replace: mocks.replace },
}));

vi.mock('@/routes', () => ({
    cashflow: ({ query }: { query: Record<string, string> }) => ({
        url: `/cashflow?${new URLSearchParams(query).toString()}`,
    }),
}));

const { useCashflowUrlSync } = await import('./use-cashflow-url-sync');

const bare: CashflowUrlState = {
    periodType: 'month',
    period: null,
    from: null,
    to: null,
    compare: false,
    category: null,
};

const august: CashflowUrlState = { ...bare, period: '2026-08' };

describe('useCashflowUrlSync', () => {
    beforeEach(() => {
        mocks.replace.mockClear();
    });

    it('writes the period into the URL without asking the server', () => {
        renderHook(() => useCashflowUrlSync(august, bare));

        expect(mocks.replace).toHaveBeenCalledOnce();

        const [params] = mocks.replace.mock.calls[0];
        expect(params.url).toBe('/cashflow?period=2026-08&period_type=month');
        // Both are load-bearing: the props callback is what makes the guard go false
        // on the next render, and preserveState defaults to false for a client-side
        // visit, which would remount the page and reset the period that drove us here.
        expect(params.preserveState).toBe(true);
        expect(typeof params.props).toBe('function');
    });

    it('leaves the URL alone once it already carries the view', () => {
        renderHook(() => useCashflowUrlSync(august, { ...august }));

        expect(mocks.replace).not.toHaveBeenCalled();
    });

    it('terminates: the props it hands back satisfy its own guard', () => {
        const { rerender } = renderHook(
            ({ initial }: { initial: CashflowUrlState }) =>
                useCashflowUrlSync(august, initial),
            { initialProps: { initial: bare } },
        );

        const [params] = mocks.replace.mock.calls[0];
        const nextProps = params.props({ ...bare, auth: {} });

        // Feeding its own output back in is what a re-render does. If this still
        // fired, the page would loop forever.
        rerender({ initial: nextProps });

        expect(mocks.replace).toHaveBeenCalledOnce();
    });

    it('writes a custom range with the comparison and the isolated category', () => {
        renderHook(() =>
            useCashflowUrlSync(
                {
                    ...bare,
                    periodType: 'custom',
                    from: '2026-09-01',
                    to: '2026-11-30',
                    compare: true,
                    category: 'restaurants-id',
                },
                bare,
            ),
        );

        expect(mocks.replace.mock.calls[0][0].url).toBe(
            '/cashflow?period_type=custom&from=2026-09-01&to=2026-11-30&compare=1&category=restaurants-id',
        );
    });

    it('drops the isolated category once the comparison is off', () => {
        renderHook(() =>
            useCashflowUrlSync({ ...august, category: 'restaurants-id' }, bare),
        );

        expect(mocks.replace.mock.calls[0][0].url).not.toContain('category');
    });
});
