import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { listenAsThePage } from './back-closes-test-page';
import { useBackCloses } from './use-back-closes';

function renderOverlays(initial: { outer: boolean; inner: boolean }) {
    const onCloseOuter = vi.fn();
    const onCloseInner = vi.fn();
    const view = renderHook(
        ({ outer, inner }) => {
            useBackCloses(outer, onCloseOuter);
            useBackCloses(outer && inner, onCloseInner);
        },
        { initialProps: initial },
    );

    return { ...view, onCloseOuter, onCloseInner };
}

describe('useBackCloses', () => {
    const pageListener = listenAsThePage();

    beforeEach(() => {
        window.history.replaceState({ page: 'transactions' }, '', '/start');
    });

    it('closes the open overlay on back without the page seeing the pop', async () => {
        const { onCloseOuter } = renderOverlays({ outer: true, inner: false });

        expect(window.history.state).toEqual({ page: 'transactions' });

        act(() => window.history.back());

        await waitFor(() => expect(onCloseOuter).toHaveBeenCalledOnce());
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('lets the page handle a pop that lands on another URL', () => {
        const { onCloseOuter } = renderOverlays({ outer: true, inner: false });

        act(() => {
            // The browser landing there, not a write of the app's.
            History.prototype.replaceState.call(
                window.history,
                null,
                '',
                '/elsewhere',
            );
            window.dispatchEvent(new PopStateEvent('popstate'));
        });

        expect(onCloseOuter).not.toHaveBeenCalled();
        expect(pageListener).toHaveBeenCalledOnce();
    });

    it('closes the innermost overlay first', async () => {
        const { onCloseOuter, onCloseInner } = renderOverlays({
            outer: true,
            inner: true,
        });

        act(() => window.history.back());

        await waitFor(() => expect(onCloseInner).toHaveBeenCalledOnce());
        expect(onCloseOuter).not.toHaveBeenCalled();
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('pops its entry again, silently, when it closes from its own UI', async () => {
        const go = vi.spyOn(window.history, 'go');
        const { rerender, onCloseOuter } = renderOverlays({
            outer: true,
            inner: false,
        });

        rerender({ outer: false, inner: false });

        expect(go).toHaveBeenCalledWith(-1);
        await new Promise((resolve) => setTimeout(resolve, 20));
        expect(pageListener).not.toHaveBeenCalled();
        expect(onCloseOuter).not.toHaveBeenCalled();
    });

    it('pops the entries of the overlays above it too', () => {
        const go = vi.spyOn(window.history, 'go');
        const { rerender } = renderOverlays({ outer: true, inner: true });

        rerender({ outer: false, inner: true });

        expect(go).toHaveBeenCalledOnce();
        expect(go).toHaveBeenCalledWith(-2);
    });

    /**
     * jsdom does not aim a traversal the way browsers do, so these hold
     * `history.go` back and land its pop by hand;
     * e2e/specs/back-closes-overlays.spec.ts covers the real thing in Chromium.
     */
    function holdTraversals() {
        const go = vi.spyOn(window.history, 'go').mockImplementation(() => {});
        // Back on the entry the overlays opened on, as the browser would be.
        const land = () =>
            act(() => {
                History.prototype.replaceState.call(
                    window.history,
                    { page: 'transactions' },
                    '',
                    '/start',
                );
                window.dispatchEvent(new PopStateEvent('popstate'));
            });

        return { go, land };
    }

    it('takes the entries out from under a visit that moved on while open', () => {
        const { go, land } = holdTraversals();
        const { unmount } = renderOverlays({ outer: true, inner: true });

        // Inertia's visit, pushed before the overlays closed.
        window.history.pushState({ page: 'dashboard' }, '', '/dashboard');

        expect(go).toHaveBeenCalledOnce();
        expect(go).toHaveBeenCalledWith(-3);

        unmount();
        expect(go).toHaveBeenCalledOnce();

        land();

        expect(window.location.pathname).toBe('/dashboard');
        expect(window.history.state).toEqual({ page: 'dashboard' });
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('does again the visit made while the pop of a closed overlay is on its way', () => {
        const { go, land } = holdTraversals();
        const { rerender } = renderOverlays({ outer: true, inner: false });

        // Closes, then visits at once: the browser aims the pop before the
        // visit's entry, and drops it.
        rerender({ outer: false, inner: false });
        expect(go).toHaveBeenCalledWith(-1);
        window.history.pushState({ page: 'dashboard' }, '', '/dashboard');
        window.history.replaceState({ page: 'dashboard', y: 1 }, '');
        expect(go).toHaveBeenCalledOnce();

        land();

        expect(window.location.pathname).toBe('/dashboard');
        expect(window.history.state).toEqual({ page: 'dashboard', y: 1 });
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('waits for its pop to land before popping again', () => {
        // WebKit folds a second `go` made before the first lands into it.
        const { go, land } = holdTraversals();
        const { rerender } = renderOverlays({ outer: true, inner: true });

        rerender({ outer: true, inner: false });
        rerender({ outer: false, inner: false });

        expect(go).toHaveBeenCalledOnce();
        expect(go).toHaveBeenLastCalledWith(-1);

        land();

        expect(go).toHaveBeenCalledTimes(2);
        expect(go).toHaveBeenLastCalledWith(-1);
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('moves its entry onto a URL replaced while it is open', () => {
        const { go, land } = holdTraversals();
        const { onCloseOuter } = renderOverlays({ outer: true, inner: false });

        // A filter, or a dealt-with query parameter, written over the entry.
        window.history.replaceState({ page: 'filtered' }, '', '/start?f=1');
        expect(go).toHaveBeenCalledWith(-1);

        land();

        // The replace lands on the page's entry, and the overlay's copy of
        // it goes back on top: back now closes onto the new URL.
        expect(window.location.search).toBe('?f=1');
        expect(window.history.state).toEqual({ page: 'filtered' });

        act(() => window.dispatchEvent(new PopStateEvent('popstate')));
        expect(onCloseOuter).toHaveBeenCalledOnce();
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('leaves the entries alone for a jump to a heading', () => {
        const go = vi.spyOn(window.history, 'go');
        renderOverlays({ outer: true, inner: false });

        window.history.pushState(null, '', '#totals');

        expect(go).not.toHaveBeenCalled();
    });

    it('gets its entry back when its owner refuses to close', async () => {
        const go = vi.spyOn(window.history, 'go');
        const onCloseOuter = vi.fn();
        // An owner busy with an operation: open whatever back asks.
        const { unmount } = renderHook(() => useBackCloses(true, onCloseOuter));

        act(() => window.history.back());
        await waitFor(() => expect(onCloseOuter).toHaveBeenCalledOnce());
        await new Promise((resolve) => setTimeout(resolve, 150));

        // Back again is still the overlay's, not the page's.
        act(() => window.history.back());
        await waitFor(() => expect(onCloseOuter).toHaveBeenCalledTimes(2));
        expect(pageListener).not.toHaveBeenCalled();

        await new Promise((resolve) => setTimeout(resolve, 150));
        unmount();
        expect(go).toHaveBeenCalledWith(-1);
    });

    it('stops waiting for a pop that never lands', () => {
        vi.useFakeTimers();

        try {
            const { go } = holdTraversals();
            const { rerender, onCloseOuter } = renderOverlays({
                outer: true,
                inner: false,
            });

            rerender({ outer: false, inner: false });
            expect(go).toHaveBeenCalledWith(-1);
            vi.advanceTimersByTime(5000);

            // The next overlay pushes at once, and back closes it.
            rerender({ outer: true, inner: false });
            act(() => window.dispatchEvent(new PopStateEvent('popstate')));

            expect(onCloseOuter).toHaveBeenCalledOnce();
        } finally {
            vi.useRealTimers();
        }
    });

    function refuseHistoryPushes() {
        return vi
            .spyOn(History.prototype, 'pushState')
            .mockImplementation(() => {
                throw new DOMException(
                    'Attempt to store more data than allowed using history.pushState()',
                    'QuotaExceededError',
                );
            });
    }

    it('opens without an entry when the browser refuses to copy the state', async () => {
        refuseHistoryPushes();
        const go = vi.spyOn(window.history, 'go');
        const { rerender, onCloseOuter } = renderOverlays({
            outer: true,
            inner: false,
        });

        // Back leaves the page, as it did before overlays had entries.
        act(() => window.history.back());
        await waitFor(() => expect(pageListener).toHaveBeenCalledOnce());
        expect(onCloseOuter).not.toHaveBeenCalled();

        // Closing it from its own UI has no entry to pop.
        rerender({ outer: false, inner: false });
        expect(go).not.toHaveBeenCalled();
    });

    it('keeps back on the page for the overlays that did get an entry', async () => {
        const { rerender, onCloseOuter, onCloseInner } = renderOverlays({
            outer: true,
            inner: false,
        });

        refuseHistoryPushes();
        rerender({ outer: true, inner: true });
        vi.restoreAllMocks();

        act(() => window.history.back());

        await waitFor(() => expect(onCloseOuter).toHaveBeenCalledOnce());
        expect(onCloseInner).not.toHaveBeenCalled();
        expect(pageListener).not.toHaveBeenCalled();
    });

    it('lets back leave the page when a refused close cannot get its entry back', async () => {
        const onClose = vi.fn();
        // An owner busy with an operation: open whatever back asks.
        renderHook(() => useBackCloses(true, onClose));

        act(() => window.history.back());
        await waitFor(() => expect(onClose).toHaveBeenCalledOnce());

        refuseHistoryPushes();
        await new Promise((resolve) => setTimeout(resolve, 150));
        vi.restoreAllMocks();

        act(() => window.history.back());
        await waitFor(() => expect(pageListener).toHaveBeenCalledOnce());
        expect(onClose).toHaveBeenCalledOnce();
    });

    it('lets the page handle back once nothing is open', async () => {
        const { rerender } = renderOverlays({ outer: true, inner: false });

        rerender({ outer: false, inner: false });
        await new Promise((resolve) => setTimeout(resolve, 20));
        act(() => window.history.back());

        await waitFor(() => expect(pageListener).toHaveBeenCalledOnce());
    });
});
