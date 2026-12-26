import {
    getOfflineStatus,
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

    async function probeUntilReachable(): Promise<void> {
        if (isProbing) {
            return;
        }

        isProbing = true;

        while (!getOfflineStatus().isOnline) {
            if (await canReachServer()) {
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
        await fetch(PROBE_URL, {
            method: 'HEAD',
            cache: 'no-store',
            signal: AbortSignal.timeout(RETRY_MS),
        });

        return true;
    } catch {
        return false;
    }
}
