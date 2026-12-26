import { cashflowUrlQuery, type CashflowUrlState } from '@/lib/cashflow-view';
import { cashflow } from '@/routes';
import type { Page, PendingVisit } from '@inertiajs/core';
import { router, usePage } from '@inertiajs/react';
import { useEffect } from 'react';

function sameQuery(
    left: Record<string, string>,
    right: Record<string, string>,
): boolean {
    const leftKeys = Object.keys(left);

    return (
        leftKeys.length === Object.keys(right).length &&
        leftKeys.every((key) => left[key] === right[key])
    );
}

/**
 * Keeps what the cashflow page is looking at (the period or custom range, the
 * comparison and the isolated category) in the URL, so a refresh or a shared
 * link lands on the same view.
 *
 * A client-side visit, not a request: the server has nothing to add here. Asking it
 * re-renders every shared prop — including ~73KB gzipped of translations for the 79%
 * of users on Spanish — to be told a period we just computed. On a bare /cashflow
 * the `period` prop is null while the formatted param never is, so the guard is
 * always true on mount: this used to cost a second full page request on every
 * open, and another on every period change.
 *
 * Two arguments are load-bearing. The `props` callback is what makes the guard go
 * false on the next render; without it this loops forever. And `preserveState` must
 * stay true, because it defaults to false for a client-side visit and the component
 * would remount, resetting the very state that drove us here.
 */
export function useCashflowUrlSync(
    state: CashflowUrlState,
    initial: CashflowUrlState,
): void {
    const query = cashflowUrlQuery(state);
    const initialQuery = cashflowUrlQuery(initial);
    const inSync = sameQuery(query, initialQuery);
    const queryKey = JSON.stringify(query);
    const listsDeferredProps =
        Object.keys(usePage().deferredProps ?? {}).length > 0;

    useEffect(() => {
        if (inSync) {
            return;
        }

        const visit = {
            url: cashflow({ query: JSON.parse(queryKey) }).url,
            props: (props: Page['props']) => ({
                ...props,
                ...state,
            }),
            preserveScroll: true,
            preserveState: true,
        };

        // Straight away when nothing is deferred. A page rendered from the
        // offline cache is one: waiting would land on top of the response that
        // is about to replace it, and Inertia would drop that response.
        if (!listsDeferredProps) {
            router.replace(visit);

            return;
        }

        let deferredRequested = false;
        const stopWatching = router.on('before', (event) => {
            deferredRequested ||=
                (
                    event.detail.visit as PendingVisit & {
                        deferredProps?: boolean;
                    }
                ).deferredProps === true;
        });

        // Not during the render: Inertia asks for the deferred props right after
        // it, and a client-side visit in between makes it drop them.
        const timeout = setTimeout(() => {
            // The new URL makes Inertia ask again for the deferred props the page
            // still lists, so once they are on their way it must not list them.
            router.replace(
                deferredRequested
                    ? { ...visit, ...{ deferredProps: undefined } }
                    : visit,
            );
        });

        return () => {
            stopWatching();
            clearTimeout(timeout);
        };
        // `state` is fully described by `queryKey`; listing it would refire on
        // every render, since the page builds a new object each time.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [inSync, queryKey, listsDeferredProps]);
}
