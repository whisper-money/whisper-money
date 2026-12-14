import * as Sentry from '@sentry/react';
import { useEffect, useRef } from 'react';

interface OverlayEntry {
    close: () => void;
    /** The URL back lands on to close it: the page's, when it was pushed. */
    href: string;
    /** Gives the overlay its entry, again after one was taken away. */
    push: () => void;
}

/** The open overlays that own a history entry, innermost last. */
const stack: OverlayEntry[] = [];
/**
 * Whether a pop we caused ourselves (taking overlay entries out of the
 * history) is on its way. Only one `history.go` is ever in flight: WebKit
 * folds a second one called before the first lands into it, firing a single
 * popstate, so further pops wait in `owedPops` until it lands.
 */
let popInFlight = false;
/** Entries still to pop once the pop in flight lands. */
let owedPops = 0;
/** Overlays waiting for our pops to land before they push their entry. */
let pendingPushes: (() => void)[] = [];
/**
 * History writes (Inertia's) made while one of our pops was on its way, done
 * again once it lands, before any pending push: the browser aims a
 * `history.go` when it is called, so the pop lands under them and drops them.
 */
let writesInFlight: (() => void)[] = [];
let stuckPopsTimer: ReturnType<typeof setTimeout> | undefined;
let listening = false;

/**
 * A same-document pop lands within a task or two, even on a busy phone. One
 * still missing after this never moved (a `go` past the start of the
 * history), and waiting on it would swallow every back that follows.
 */
const STUCK_POPS_MS = 5000;
/** How long an overlay has to close once back asked it to. */
const REFUSED_CLOSE_MS = 100;

/**
 * The browser's own history writes, past whatever wraps them on the instance
 * (analytics): our entries are copies, not visits. They never throw: Safari
 * caps the size of a document's history state and refuses a write past it
 * (`QuotaExceededError`), and these run from effects and event handlers. Each
 * returns whether the write happened, and leaves a breadcrumb when it did not.
 * A replayed write that is refused is lost: a missing back step, not a crash.
 */
function nativePush(...args: Parameters<History['pushState']>): boolean {
    return attemptWrite(() =>
        History.prototype.pushState.apply(window.history, args),
    );
}

function nativeReplace(...args: Parameters<History['replaceState']>): boolean {
    return attemptWrite(() =>
        History.prototype.replaceState.apply(window.history, args),
    );
}

function attemptWrite(write: () => void): boolean {
    try {
        write();

        return true;
    } catch (error) {
        Sentry.addBreadcrumb({
            category: 'history',
            level: 'warning',
            message: 'Back-closes history write refused',
            data: {
                error: error instanceof Error ? error.name : String(error),
            },
        });

        return false;
    }
}

function settlePops(): void {
    clearTimeout(stuckPopsTimer);
    popInFlight = false;
    owedPops = 0;

    const pushes = pendingPushes;
    pendingPushes = [];
    pushes.forEach((push) => push());
}

/**
 * Must run before Inertia's own popstate handler, so a pop that only closes
 * an overlay never reaches it: Inertia would remount the page from the
 * history entry, closing everything at once.
 */
function onPopState(event: PopStateEvent): void {
    if (popInFlight) {
        event.stopImmediatePropagation();

        if (owedPops > 0) {
            const entries = owedPops;
            owedPops = 0;
            goBack(entries);

            return;
        }

        const writes = writesInFlight;
        writesInFlight = [];
        writes.forEach((write) => write());
        settlePops();

        return;
    }

    const top = stack.pop();

    if (top === undefined) {
        return;
    }

    if (window.location.href !== top.href) {
        // A jump past the page (the long-press back menu, or forward): let
        // Inertia restore that entry, which remounts the page anyway.
        stack.length = 0;

        return;
    }

    event.stopImmediatePropagation();
    top.close();
    // An owner that refused to close (an operation still running) keeps its
    // overlay open: it gets its entry back, so back stays on the page.
    setTimeout(top.push, REFUSED_CLOSE_MS);
}

function goBack(entries: number): void {
    popInFlight = true;
    clearTimeout(stuckPopsTimer);
    stuckPopsTimer = setTimeout(() => {
        // Never landed, so the writes it held are still in place.
        writesInFlight = [];
        settlePops();
    }, STUCK_POPS_MS);
    window.history.go(-entries);
}

function popSilently(entries: number): void {
    if (popInFlight) {
        owedPops += entries;
    } else {
        goBack(entries);
    }
}

/** Takes every overlay entry out, to push them again once the pop lands. */
function takeEntriesOut(): void {
    const entries = stack.splice(0);
    pendingPushes.push(...entries.map((entry) => entry.push));
    popSilently(entries.length);
}

function withoutHash(href: string): string {
    return href.split('#')[0];
}

/**
 * Watches the history writes made by others (Inertia's). One made while our
 * pop is on its way is done again once the pop lands. A visit made while
 * overlays hold entries takes them out from under the new page, so back from
 * it returns to the page they opened on, in one step. A URL replaced under
 * open overlays (a filter, a dealt-with parameter) moves their entries onto
 * it, so closing them does not bring the old one back.
 */
function watchHistoryWrites(): void {
    const history = window.history;
    const push = history.pushState;
    const replace = history.replaceState;

    history.pushState = function (...args) {
        const from = window.location.href;
        push.apply(history, args);

        const inFlight = popInFlight;
        const visit = withoutHash(from) !== withoutHash(window.location.href);

        if (inFlight) {
            writesInFlight.push(() => nativePush(...args));
        }

        if (!visit || stack.length === 0) {
            return;
        }

        const leftBehind = stack.length;
        stack.length = 0;

        if (!inFlight) {
            writesInFlight.push(() => nativePush(...args));
        }

        // Mid-pop, the browser drops this entry; otherwise it is the
        // topmost one to step back over.
        popSilently(inFlight ? leftBehind : leftBehind + 1);
    };

    history.replaceState = function (...args) {
        const from = window.location.href;
        replace.apply(history, args);

        if (popInFlight) {
            writesInFlight.push(() => nativeReplace(...args));
        } else if (stack.length > 0 && window.location.href !== from) {
            writesInFlight.push(() => nativeReplace(...args));
            takeEntriesOut();
        }
    };
}

/**
 * Listens for the browser's back. Call it before `createInertiaApp`: on the
 * window, listeners run in the order they were added, and only one added
 * before Inertia's can keep a pop from it.
 */
export function installBackClosesOverlays(): void {
    if (!listening) {
        window.addEventListener('popstate', onPopState);
        watchHistoryWrites();
        listening = true;
    }
}

/**
 * Gives an open overlay its own history entry, a copy of the current one,
 * so the browser's back closes it instead of leaving the page. Returns the
 * release to call once it closes: when it closed some other way, the entry
 * (and those of the overlays above it) is popped again, unless a visit has
 * already taken it out.
 */
function pushOverlay(close: () => void): () => void {
    installBackClosesOverlays();

    let released = false;
    const entry: OverlayEntry = {
        close,
        href: window.location.href,
        push: () => {
            if (released || stack.includes(entry)) {
                return;
            }

            if (popInFlight) {
                pendingPushes.push(entry.push);

                return;
            }

            entry.href = window.location.href;

            // Refused (the state is too big to copy again): the overlay goes
            // without an entry, and back leaves the page as it did before.
            if (nativePush(window.history.state, '', entry.href)) {
                stack.push(entry);
            }
        },
    };

    entry.push();

    return () => {
        released = true;

        const index = stack.indexOf(entry);

        if (index === -1) {
            return;
        }

        const entries = stack.length - index;
        stack.length = index;
        popSilently(entries);
    };
}

/**
 * While `open`, the browser's back (or the phone's back gesture) calls
 * `onClose` and stays on the page: a dialog, sheet or drawer, or a view
 * opened inside one. Nested ones close innermost first.
 */
export function useBackCloses(open: boolean, onClose: () => void): void {
    const latestOnClose = useRef(onClose);

    useEffect(() => {
        latestOnClose.current = onClose;
    });

    useEffect(() => {
        if (!open) {
            return;
        }

        return pushOverlay(() => latestOnClose.current());
    }, [open]);
}

/** Forgets every overlay, for tests. */
export function resetBackClosesForTests(): void {
    clearTimeout(stuckPopsTimer);
    stack.length = 0;
    popInFlight = false;
    owedPops = 0;
    pendingPushes = [];
    writesInFlight = [];
}
