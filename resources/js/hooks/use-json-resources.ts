import { fetchDatedJson } from '@/lib/fetch-json';
import { isLeavingPage } from '@/lib/leave-page';
import {
    cachedJson,
    storeJson,
} from '@/lib/offline/install-offline-page-cache';
import {
    getOfflineStatus,
    setRequestFailed,
    showingCachedJson,
    subscribeToOfflineStatus,
} from '@/lib/offline/offline-status';
import { usePageRefreshed } from '@/lib/page-refresh';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

export interface JsonResource<T> {
    /** While loading, the last answer: it may be about the URLs before. */
    data: T | null;
    /** Nothing to show for these URLs yet, not even a stored answer. */
    isLoading: boolean;
    hasError: boolean;
}

const SEPARATOR = '\n';

/**
 * The JSON at every one of `urls`, in order, refetched whenever they change;
 * nothing while there are none. The answers kept for offline use are there from
 * the first render, until the server's replace them. Answers that settle after
 * the URLs moved on are dropped, so a quick series of period changes cannot
 * paint an older one last.
 */
export function useJsonResources<T extends unknown[]>(
    urls: string[],
): JsonResource<T> & { refetch: () => void } {
    const key = urls.join(SEPARATOR);
    const [settled, setSettled] = useState<{
        key: string;
        data: T | null;
        /** When the service worker's copy is from, if that is what came. */
        cachedAt: number | null;
    } | null>(null);
    const [attempt, setAttempt] = useState(0);
    const refetch = useCallback(() => setAttempt((count) => count + 1), []);
    usePageRefreshed(refetch);
    const cached = useMemo(() => {
        const entries = splitKey(key).map(cachedJson);

        return key !== '' && entries.every((entry) => entry !== undefined)
            ? {
                  data: entries.map(({ answer }) => answer) as T,
                  at: Math.min(...entries.map(({ cachedAt }) => cachedAt)),
              }
            : null;
    }, [key]);
    const cachedAt =
        settled?.key === key ? settled.cachedAt : (cached?.at ?? null);
    /** The URLs already being asked for again after dying on the network. */
    const retriedKey = useRef<string | null>(null);

    useEffect(
        () => (cachedAt === null ? undefined : showingCachedJson(cachedAt)),
        [cachedAt],
    );

    useEffect(() => {
        if (key === '') {
            return;
        }

        let cancelled = false;
        let stopWaiting = () => {};
        const requested = splitKey(key);

        // Asks again when the server is back, whichever request finds out (not
        // the `online` event: any answer clears the status without it). Once
        // only while the browser has a connection: the server may be back for
        // everything but this, and it would be asked non-stop.
        const askAgainOnline = (): boolean => {
            if (retriedKey.current === key && navigator.onLine) {
                return false;
            }

            if (!isLeavingPage()) {
                retriedKey.current = key;
                setRequestFailed(true);
                stopWaiting = subscribeToOfflineStatus(() => {
                    if (getOfflineStatus().isOnline) {
                        stopWaiting();
                        refetch();
                    }
                });
            }

            return true;
        };

        Promise.all(requested.map((url) => fetchDatedJson(url)))
            .then((answers) => {
                if (cancelled) {
                    return;
                }

                const copies = answers.flatMap(
                    ({ cachedAt }) => cachedAt ?? [],
                );

                // A copy is never stored: it would be stamped as new.
                answers.forEach(({ answer, cachedAt }, index) => {
                    if (cachedAt === null) {
                        storeJson(requested[index], answer);
                    }
                });

                if (copies.length === 0) {
                    retriedKey.current = null;
                } else if (!askAgainOnline()) {
                    setSettled({ key, data: null, cachedAt: null });

                    return;
                }

                setSettled({
                    key,
                    data: answers.map(({ answer }) => answer) as T,
                    cachedAt: copies.length > 0 ? Math.min(...copies) : null,
                });
            })
            .catch((error) => {
                if (cancelled) {
                    return;
                }

                // Out of reach (fetch rejects with a TypeError), not refused:
                // the stored answer stays, under the offline notice.
                if (
                    cached !== null &&
                    error instanceof TypeError &&
                    askAgainOnline()
                ) {
                    return;
                }

                console.error('Failed to fetch the figures:', error);
                // Asked for again and failed: the figures on screen still hold.
                setSettled((shown) =>
                    shown?.key === key &&
                    shown.data !== null &&
                    shown.cachedAt === null
                        ? shown
                        : { key, data: null, cachedAt: null },
                );
            });

        return () => {
            cancelled = true;
            stopWaiting();
        };
    }, [key, attempt, cached, refetch]);

    if (key === '') {
        return { data: null, isLoading: false, hasError: false, refetch };
    }

    if (settled?.key === key) {
        return {
            data: settled.data,
            isLoading: false,
            hasError: settled.data === null,
            refetch,
        };
    }

    return {
        data: cached?.data ?? settled?.data ?? null,
        isLoading: cached === null,
        hasError: false,
        refetch,
    };
}

function splitKey(key: string): string[] {
    return key === '' ? [] : key.split(SEPARATOR);
}
