import {
    getOfflineStatus,
    isServerDown,
    subscribeToOfflineStatus,
} from './offline/offline-status';

const RETRY_MS = 5_000;

/** A small static file, and a HEAD, which the service worker never answers. */
const PROBE_URL = '/favicon/favicon.ico';

/**
 * Notices that the server is back when the browser does not say so.
 *
 * One request dying on the network marks the app offline, and with that
 * read-only, though the browser never lost its connection and no `online`
 * event is coming; and some browsers report offline wrongly (VPNs, virtual
 * adapters). Either would lock a user who can reach the server out of saving.
 * So ask right away and every few seconds, and once the server answers raise
 * the event the browser did not: the offline page cache then clears the status
 * and refreshes the page.
 */
export function installConnectionRecovery(): void {
    let isProbing = false;
    let reachedAt = -Infinity;

    async function probeUntilReachable(): Promise<void> {
        if (isProbing) {
            return;
        }

        isProbing = true;

        while (!getOfflineStatus().isOnline) {
            // Reached a moment ago and offline again: the server answers this but
            // not the page, which would be asked for non-stop.
            const isTooSoon = Date.now() - reachedAt < RETRY_MS;

            if (!isTooSoon && (await canReachServer())) {
                reachedAt = Date.now();
                window.dispatchEvent(new Event('online'));
            } else {
                await new Promise((resolve) => setTimeout(resolve, RETRY_MS));
            }
        }

        isProbing = false;
    }

    subscribeToOfflineStatus(() => void probeUntilReachable());
    void probeUntilReachable();
}

async function canReachServer(): Promise<boolean> {
    try {
        const response = await fetch(PROBE_URL, {
            method: 'HEAD',
            cache: 'no-store',
            signal: AbortSignal.timeout(RETRY_MS),
        });

        return !isServerDown(response.status);
    } catch {
        return false;
    }
}
