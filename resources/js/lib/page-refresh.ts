import type { PageProps } from '@inertiajs/core';
import { useEffect, useRef } from 'react';

/** `wasCopy`: {@link useCopyReplaced} was told of the same props already. */
type Listener = (props: PageProps, wasCopy?: boolean) => void;

const refreshListeners = new Set<Listener>();
const copyListeners = new Set<Listener>();

/** Tells the page on screen that its props were refreshed under it. */
export function announcePageRefreshed(props: PageProps, wasCopy = false): void {
    refreshListeners.forEach((listener) => listener(props, wasCopy));
}

/** Tells the page on screen that it was a stored copy and is fresh now. */
export function announceCopyReplaced(props: PageProps): void {
    copyListeners.forEach((listener) => listener(props));
}

/**
 * Calls back when the page's props were refreshed without remounting it, for
 * what is on screen but not drawn from the props: rows copied into state,
 * figures asked for apart.
 */
export function usePageRefreshed(callback: Listener): void {
    useListener(refreshListeners, callback);
}

/**
 * Calls back when the page was drawn from the copy kept on the device and the
 * server's own props have taken its place, without remounting it: what was
 * copied from the props into state is still the old copy's.
 */
export function useCopyReplaced(callback: (props: PageProps) => void): void {
    useListener(copyListeners, callback);
}

function useListener(listeners: Set<Listener>, callback: Listener): void {
    const latest = useRef(callback);

    useEffect(() => {
        latest.current = callback;
    });

    useEffect(() => {
        const listener: Listener = (...news) => latest.current(...news);

        listeners.add(listener);

        return () => {
            listeners.delete(listener);
        };
    }, [listeners]);
}
