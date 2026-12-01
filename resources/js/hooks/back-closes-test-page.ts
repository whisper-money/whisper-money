import { afterEach, beforeEach, vi } from 'vitest';
import {
    installBackClosesOverlays,
    resetBackClosesForTests,
} from './use-back-closes';

/**
 * Installs back-closes as app.tsx does, before a listener standing in for
 * Inertia's popstate handler (which remounts the page), and forgets every
 * overlay after each test. Returns that listener.
 */
export function listenAsThePage() {
    const pageListener = vi.fn();

    beforeEach(() => {
        installBackClosesOverlays();
        window.addEventListener('popstate', pageListener);
    });

    afterEach(() => {
        window.removeEventListener('popstate', pageListener);
        pageListener.mockClear();
        resetBackClosesForTests();
        vi.restoreAllMocks();
    });

    return pageListener;
}
