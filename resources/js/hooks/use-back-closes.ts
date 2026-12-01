import { useEffect, useRef } from 'react';

interface OverlayEntry {
    close: () => void;
    /** Where the entry was pushed: gone once a visit has left that URL. */
    href: string;
}

/** The open overlays that own a history entry, innermost last. */
const stack: OverlayEntry[] = [];
/** Pops we caused ourselves, by closing an overlay from its own UI. */
let silentPops = 0;
/** Overlays that opened while one of our pops was still on its way. */
let pendingPushes: (() => void)[] = [];
/**
 * History writes (Inertia's visits) made while one of our pops was on its
 * way, done again once it lands: the browser aims a `history.go` when it is
 * called, so the pop would otherwise land under them and undo the visit.
 */
let writesInFlight: (() => void)[] = [];
let listening = false;
/** The browser's own `pushState`, for the entries we push ourselves. */
let pushEntry: History['pushState'] = (...args) =>
    window.history.pushState(...args);

/**
 * Must run before Inertia's own popstate handler, so a pop that only closes
 * an overlay never reaches it: Inertia would remount the page from the
 * history entry, closing everything at once.
 */
function onPopState(event: PopStateEvent): void {
    if (silentPops > 0) {
        silentPops--;
        event.stopImmediatePropagation();

        if (silentPops === 0) {
            const writes = writesInFlight;
            const pushes = pendingPushes;
            writesInFlight = [];
            pendingPushes = [];
            writes.forEach((write) => write());
            pushes.forEach((push) => push());
        }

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
}

function popSilently(entries: number): void {
    silentPops++;
    window.history.go(-entries);
}

/**
 * Watches the history writes made by others (Inertia's visits). One made
 * while our pop is on its way is done again once the pop lands. A visit made
 * while overlays hold entries takes those entries out from under the new
 * page, so back from it returns to the page they opened on, in one step.
 */
function watchHistoryWrites(): void {
    const history = window.history;
    const push = history.pushState;
    const replace = history.replaceState;
    pushEntry = (...args) => push.apply(history, args);

    history.pushState = function (...args) {
        push.apply(history, args);

        const leftBehind = stack.length;
        const inFlight = silentPops > 0;
        stack.length = 0;

        if (inFlight || leftBehind > 0) {
            writesInFlight.push(() => push.apply(history, args));
        }

        if (leftBehind > 0) {
            // Mid-pop, the browser drops this entry; otherwise it is the
            // topmost one to step back over.
            popSilently(inFlight ? leftBehind : leftBehind + 1);
        }
    };

    history.replaceState = function (...args) {
        replace.apply(history, args);

        if (silentPops > 0) {
            writesInFlight.push(() => replace.apply(history, args));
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

    const entry: OverlayEntry = { close, href: window.location.href };
    let released = false;
    const push = () => {
        if (released) {
            return;
        }

        entry.href = window.location.href;
        pushEntry(window.history.state, '', entry.href);
        stack.push(entry);
    };

    if (silentPops > 0) {
        pendingPushes.push(push);
    } else {
        push();
    }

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
    stack.length = 0;
    silentPops = 0;
    pendingPushes = [];
    writesInFlight = [];
}
