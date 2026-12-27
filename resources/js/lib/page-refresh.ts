import type { PageProps } from '@inertiajs/core';
import { useEffect, useRef } from 'react';

type Listener = (props: PageProps) => void;

const listeners = new Set<Listener>();

/** Tells the page on screen that its props were refreshed under it. */
export function announcePageRefreshed(props: PageProps): void {
    listeners.forEach((listener) => listener(props));
}

/**
 * Calls back when the page's props were refreshed without remounting it
 * (`refreshShownPage()`), for what is on screen but not drawn from the props:
 * rows copied into state, figures asked for apart.
 */
export function usePageRefreshed(callback: Listener): void {
    const latest = useRef(callback);

    useEffect(() => {
        latest.current = callback;
    });

    useEffect(() => {
        const listener: Listener = (props) => latest.current(props);

        listeners.add(listener);

        return () => {
            listeners.delete(listener);
        };
    }, []);
}
