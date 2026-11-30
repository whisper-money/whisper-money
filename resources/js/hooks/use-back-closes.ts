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
let listening = false;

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
            const pushes = pendingPushes;
            pendingPushes = [];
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

/**
 * Listens for the browser's back. Call it before `createInertiaApp`: on the
 * window, listeners run in the order they were added, and only one added
 * before Inertia's can keep a pop from it.
 */
export function installBackClosesOverlays(): void {
    if (!listening) {
        window.addEventListener('popstate', onPopState);
        listening = true;
    }
}

/**
 * Gives an open overlay its own history entry, a copy of the current one,
 * so the browser's back closes it instead of leaving the page. Returns the
 * release to call once it closes: when it closed some other way, the entry
 * (and those of the overlays above it) is popped again, unless a visit has
 * already moved on from it.
 */
function pushOverlay(close: () => void): () => void {
    installBackClosesOverlays();

    const entry: OverlayEntry = { close, href: window.location.href };
    let pushed = false;
    let released = false;
    const push = () => {
        if (released) {
            return;
        }

        window.history.pushState(window.history.state, '', entry.href);
        stack.push(entry);
        pushed = true;
    };

    if (silentPops > 0) {
        pendingPushes.push(push);
    } else {
        push();
    }

    return () => {
        released = true;

        const index = pushed ? stack.indexOf(entry) : -1;

        if (index === -1) {
            return;
        }

        const entries = stack.length - index;
        stack.length = index;

        if (window.location.href === entry.href) {
            silentPops++;
            window.history.go(-entries);
        }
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
}
