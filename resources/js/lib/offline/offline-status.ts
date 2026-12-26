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
/** Path and query of the cached page on screen. */
let cachedUrl: string | null = null;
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
    cachedUrl = pathAndQuery(url);
    cachedAt = at;
    publish();
}

export function showingFreshPage(): void {
    cachedUrl = null;
    cachedAt = null;
    publish();
}

/** Whether a request for `url` is the revalidation of the cached page on screen. */
export function isRevalidatingCachedPage(url: string): boolean {
    return cachedUrl !== null && cachedUrl === pathAndQuery(url);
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

/** Test helper: back to a fresh, online state. */
export function resetOfflineStatus(): void {
    browserOnline = true;
    requestFailed = false;
    cachedAt = null;
    cachedUrl = null;
    snapshot = { isOnline: true, cachedAt: null };
    listeners.clear();
}
