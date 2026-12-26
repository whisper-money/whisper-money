/**
 * What the offline UI needs to know, kept outside React so the router wiring
 * in `install-offline-page-cache.ts` can update it. Read it from components
 * with `useOfflineStatus()`.
 */
export interface OfflineStatus {
    /**
     * False while the browser says it is offline, or after a request died on
     * the network and nothing has got through since.
     */
    isOnline: boolean;
    /**
     * When the data on screen was cached (epoch ms), or null when it came
     * fresh from the server.
     */
    cachedAt: number | null;
}

let browserOnline = typeof navigator === 'undefined' ? true : navigator.onLine;
let requestFailed = false;
let cachedAt: number | null = null;
/** Path of the cached page on screen. */
let cachedPath: string | null = null;
let snapshot: OfflineStatus = { isOnline: browserOnline, cachedAt };

const listeners = new Set<() => void>();

const SERVER_SNAPSHOT: OfflineStatus = { isOnline: true, cachedAt: null };

function publish(): void {
    const next = { isOnline: browserOnline && !requestFailed, cachedAt };

    if (
        next.isOnline === snapshot.isOnline &&
        next.cachedAt === snapshot.cachedAt
    ) {
        return;
    }

    snapshot = next;
    listeners.forEach((listener) => listener());
}

export function getOfflineStatus(): OfflineStatus {
    return snapshot;
}

export function getServerOfflineStatus(): OfflineStatus {
    return SERVER_SNAPSHOT;
}

export function subscribeToOfflineStatus(listener: () => void): () => void {
    listeners.add(listener);

    return () => listeners.delete(listener);
}

/** Path and query of a page or request URL: what identifies a cached page. */
export function pathAndQuery(url: string | URL): string {
    const parsed =
        typeof url === 'string' ? new URL(url, window.location.origin) : url;

    return parsed.pathname + parsed.search;
}

export function showingCachedPage(url: string, at: number): void {
    cachedPath = new URL(url, window.location.origin).pathname;
    cachedAt = at;
    publish();
}

export function showingFreshPage(): void {
    cachedPath = null;
    cachedAt = null;
    publish();
}

/**
 * Whether a request for `url` is for the cached page on screen: its refresh,
 * or a deferred group or filter of it. By path, since a page may rewrite its
 * query on mount (cashflow's default period).
 */
export function isRevalidatingCachedPage(url: string): boolean {
    return (
        cachedPath !== null &&
        cachedPath === new URL(url, window.location.origin).pathname
    );
}

export function setBrowserOnline(online: boolean): void {
    browserOnline = online;

    if (online) {
        requestFailed = false;
    }

    publish();
}

export function setRequestFailed(failed: boolean): void {
    requestFailed = failed;
    publish();
}
