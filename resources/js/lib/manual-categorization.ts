import { getStorage } from '@/lib/safe-storage';

/**
 * How many uncategorized transactions the user has given a category by hand
 * in this browser session: the inline category picker, the edit dialog and
 * the bulk bar (one per transaction it reaches). A screen that cares, such as
 * the second offer on the transactions list, reads the count and listens for
 * changes, so the tables report what happened without knowing who is
 * listening.
 */
const COUNT_KEY = 'manual-categorizations';
/** Whose count it is: a tab that changes account starts from zero. */
const OWNER_KEY = 'manual-categorizations-owner';
const EVENT_NAME = 'manual-categorization';
const CATEGORIZED_EVENT_NAME = 'transactions-categorized';

/**
 * The count for a browser that blocks storage, so it still adds up for as
 * long as the page lives.
 */
let countInMemory = 0;

function readSession(key: string): string | null {
    try {
        return getStorage('session')?.getItem(key) ?? null;
    } catch {
        return null;
    }
}

function writeSession(key: string, value: string): void {
    try {
        getStorage('session')?.setItem(key, value);
    } catch {
        // Storage disabled or full: the in-memory count still holds.
    }
}

function currentCount(): number {
    if (getStorage('session') === undefined) {
        return countInMemory;
    }

    const stored = Number(readSession(COUNT_KEY));

    return Number.isFinite(stored) && stored > 0 ? stored : 0;
}

/**
 * The session's count for `userId`. A count left by another account in this
 * tab is dropped rather than handed over.
 */
export function manualCategorizationCount(userId: string): number {
    const owner = readSession(OWNER_KEY);

    if (owner !== userId) {
        if (owner !== null) {
            writeSession(COUNT_KEY, '0');
            countInMemory = 0;
        }
        writeSession(OWNER_KEY, userId);
    }

    return currentCount();
}

/** Counts `count` uncategorized transactions just categorized by hand. */
export function recordManualCategorization(count = 1): void {
    if (count <= 0) {
        return;
    }

    const total = currentCount() + count;

    countInMemory = total;
    writeSession(COUNT_KEY, String(total));

    window.dispatchEvent(new CustomEvent(EVENT_NAME, { detail: total }));
    announceCategorized();
}

/**
 * Says that transactions just got a category, without counting them: for the
 * one-by-one flow, which must not bring the second offer closer.
 */
export function announceCategorized(): void {
    window.dispatchEvent(new Event(CATEGORIZED_EVENT_NAME));
}

/** Calls `listener` whenever transactions get a category, counted or not. */
export function onCategorized(listener: () => void): () => void {
    window.addEventListener(CATEGORIZED_EVENT_NAME, listener);

    return () => window.removeEventListener(CATEGORIZED_EVENT_NAME, listener);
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
