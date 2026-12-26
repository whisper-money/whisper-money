import {
    getOfflineStatus,
    subscribeToOfflineStatus,
} from './offline/offline-status';

const RETRY_MS = 5_000;

/** A small static file, and a HEAD, which the service worker never answers. */
const PROBE_URL = '/favicon/favicon.ico';

/**
 * Notices that the server is back when the browser cannot.
 *
 * One request dying on the network marks the app offline, and with that
 * read-only, until another gets through. If the browser never lost its own
 * connection there is no `online` event coming, and a user who stays on the
 * page would be locked out of saving after a single blip. So ask every few
 * seconds, and once the server answers raise the event the browser did not:
 * the offline page cache then clears the status and refreshes the page.
 */
export function installConnectionRecovery(): void {
    let isProbing = false;

    const isServerUnreachable = () =>
        !getOfflineStatus().isOnline && navigator.onLine;

    async function probeUntilReachable(): Promise<void> {
        if (isProbing) {
            return;
        }

        isProbing = true;

        while (isServerUnreachable()) {
            await new Promise((resolve) => setTimeout(resolve, RETRY_MS));

            if (isServerUnreachable() && (await canReachServer())) {
                window.dispatchEvent(new Event('online'));
            }
        }

        isProbing = false;
    }

    subscribeToOfflineStatus(() => void probeUntilReachable());
}

async function canReachServer(): Promise<boolean> {
    try {
        await fetch(PROBE_URL, { method: 'HEAD', cache: 'no-store' });

        return true;
    } catch {
        return false;
    }
}
