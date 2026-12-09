import { getStorage } from '@/lib/safe-storage';

/**
 * How many transactions the user has given a category by hand in this browser
 * session: the inline category picker, the edit dialog and the bulk bar (one
 * per transaction it reaches). A screen that cares, such as the second offer
 * on the transactions list, reads the count and listens for changes, so the
 * tables report what happened without knowing who is listening.
 */
const STORAGE_KEY = 'manual-categorizations';
const EVENT_NAME = 'manual-categorization';

export function manualCategorizationCount(): number {
    try {
        const stored = Number(getStorage('session')?.getItem(STORAGE_KEY));

        return Number.isFinite(stored) && stored > 0 ? stored : 0;
    } catch {
        return 0;
    }
}

/** Counts `count` transactions just categorized by hand. */
export function recordManualCategorization(count = 1): void {
    if (count <= 0) {
        return;
    }

    const total = manualCategorizationCount() + count;

    try {
        getStorage('session')?.setItem(STORAGE_KEY, String(total));
    } catch {
        // Storage disabled or full: listeners on this page still hear it.
    }

    window.dispatchEvent(new CustomEvent(EVENT_NAME, { detail: total }));
}

/**
 * Calls `listener` with the new session total after every manual
 * categorization; returns the unsubscribe.
 */
export function onManualCategorization(
    listener: (total: number) => void,
): () => void {
    const handle = (event: Event) =>
        listener((event as CustomEvent<number>).detail);

    window.addEventListener(EVENT_NAME, handle);

    return () => window.removeEventListener(EVENT_NAME, handle);
}
