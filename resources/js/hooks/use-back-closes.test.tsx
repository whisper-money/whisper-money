import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
    installBackClosesOverlays,
    resetBackClosesForTests,
    useBackCloses,
} from './use-back-closes';

/** Stands in for Inertia's popstate handler, which remounts the page. */
const pageListener = vi.fn();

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
    beforeEach(() => {
        // As app.tsx does: before the page's (Inertia's) listener.
        installBackClosesOverlays();
        window.history.replaceState({ page: 'transactions' }, '', '/start');
        window.addEventListener('popstate', pageListener);
    });

    afterEach(() => {
        window.removeEventListener('popstate', pageListener);
        pageListener.mockClear();
        resetBackClosesForTests();
        vi.restoreAllMocks();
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
            window.history.replaceState(null, '', '/elsewhere');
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

    it('leaves history alone once a visit has moved on to another page', () => {
        const go = vi.spyOn(window.history, 'go');
        const { unmount } = renderOverlays({ outer: true, inner: false });

        window.history.pushState({ page: 'dashboard' }, '', '/dashboard');
        unmount();

        expect(go).not.toHaveBeenCalled();
    });

    it('lets the page handle back once nothing is open', async () => {
        const { rerender } = renderOverlays({ outer: true, inner: false });

        rerender({ outer: false, inner: false });
        await new Promise((resolve) => setTimeout(resolve, 20));
        act(() => window.history.back());

        await waitFor(() => expect(pageListener).toHaveBeenCalledOnce());
    });
});
