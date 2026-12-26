import { type CashflowUrlState } from '@/lib/cashflow-view';
import { renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({
    page: {} as { deferredProps?: Record<string, string[]> },
    replace: vi.fn(),
    on: vi.fn<
        (event: string, callback: (event: unknown) => void) => () => void
    >(() => () => undefined),
}));

vi.mock('@inertiajs/react', () => ({
    router: { replace: mocks.replace, on: mocks.on },
    usePage: () => mocks.page,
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
        vi.useFakeTimers();
        mocks.replace.mockClear();
        mocks.on.mockClear();
        mocks.page = { deferredProps: { default: ['forecastRestOfMonth'] } };
    });

    afterEach(() => {
        vi.useRealTimers();
    });

    it('waits for the render to finish, so Inertia keeps the deferred props', () => {
        renderHook(() => useCashflowUrlSync(august, bare));

        expect(mocks.replace).not.toHaveBeenCalled();

        vi.runAllTimers();

        expect(mocks.replace).toHaveBeenCalledOnce();
    });

    it('does not wait when nothing is deferred, so it never lands on top of the response', () => {
        mocks.page = {};
        renderHook(() => useCashflowUrlSync(august, bare));

        expect(mocks.replace).toHaveBeenCalledOnce();
    });

    it('does not make Inertia ask twice for deferred props already requested', () => {
        renderHook(() => useCashflowUrlSync(august, bare));

        const [, onBefore] = mocks.on.mock.calls[0];
        onBefore({ detail: { visit: { deferredProps: true } } });
        vi.runAllTimers();

        const [params] = mocks.replace.mock.calls[0];
        expect(params).toHaveProperty('deferredProps', undefined);
    });

    it('leaves deferred props not requested yet for Inertia to ask for', () => {
        renderHook(() => useCashflowUrlSync(august, bare));
        vi.runAllTimers();

        const [params] = mocks.replace.mock.calls[0];
        expect(params).not.toHaveProperty('deferredProps');
    });

    it('does not rewrite the URL of the page the user left for', () => {
        const { unmount } = renderHook(() => useCashflowUrlSync(august, bare));

        unmount();
        vi.runAllTimers();

        expect(mocks.replace).not.toHaveBeenCalled();
    });

    it('writes the period into the URL without asking the server', () => {
        renderHook(() => useCashflowUrlSync(august, bare));
        vi.runAllTimers();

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
        vi.runAllTimers();

        expect(mocks.replace).not.toHaveBeenCalled();
    });

    it('terminates: the props it hands back satisfy its own guard', () => {
        const { rerender } = renderHook(
            ({ initial }: { initial: CashflowUrlState }) =>
                useCashflowUrlSync(august, initial),
            { initialProps: { initial: bare } },
        );
        vi.runAllTimers();

        const [params] = mocks.replace.mock.calls[0];
        const nextProps = params.props({ ...bare, auth: {} });

        // Feeding its own output back in is what a re-render does. If this still
        // fired, the page would loop forever.
        rerender({ initial: nextProps });
        vi.runAllTimers();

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
        vi.runAllTimers();

        expect(mocks.replace.mock.calls[0][0].url).toBe(
            '/cashflow?period_type=custom&from=2026-09-01&to=2026-11-30&compare=1&category=restaurants-id',
        );
    });

    it('drops the isolated category once the comparison is off', () => {
        renderHook(() =>
            useCashflowUrlSync({ ...august, category: 'restaurants-id' }, bare),
        );
        vi.runAllTimers();

        expect(mocks.replace.mock.calls[0][0].url).not.toContain('category');
    });
});
