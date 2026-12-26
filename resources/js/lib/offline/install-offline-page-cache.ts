import { logout } from '@/routes';
import type { Page, PendingVisit } from '@inertiajs/core';
import { router } from '@inertiajs/react';
import { db, withDb } from '../dexie-db';
import {
    pathAndQuery,
    setBrowserOnline,
    setRequestFailed,
    showingCachedPage,
    showingFreshPage,
} from './offline-status';
import {
    cachedPageForVisit,
    fillDeferredPropsFromShownPage,
    PageCache,
    pageCacheKey,
    pageOwner,
    shouldStorePage,
    storedPage,
    type PageCacheBackend,
} from './page-cache';

/**
 * Inserted by the service worker (public/sw.js) right after `<head>` when it
 * answers a navigation from its cache: when that HTML was cached, epoch ms.
 */
const SW_CACHED_AT_META = 'wm-sw-cached-at';

/** Every Cache API cache the service worker creates starts with this. */
const SW_CACHE_PREFIX = 'wm-';

/** Marks the page's own (non-deferred) props as stale in {@link staleProps}. */
const BASE_PROPS = '*';

const dexieBackend: PageCacheBackend = {
    loadForUser: (userId) =>
        withDb(
            () => db.inertia_pages.where('user_id').equals(userId).toArray(),
            [],
        ),
    put: (entry) =>
        withDb(async () => {
            await db.inertia_pages.put(entry);
        }, undefined),
    remove: (keys) =>
        withDb(() => db.inertia_pages.bulkDelete(keys), undefined),
    hasEntriesNotOwnedBy: (userId) =>
        withDb(async () => {
            const count =
                userId === null
                    ? await db.inertia_pages.count()
                    : await db.inertia_pages
                          .where('user_id')
                          .notEqual(userId)
                          .count();

            return count > 0;
        }, false),
    clear: () => withDb(() => db.inertia_pages.clear(), undefined),
};

async function deleteServiceWorkerCaches(): Promise<void> {
    try {
        if (typeof caches === 'undefined') {
            return;
        }

        const names = await caches.keys();

        await Promise.all(
            names
                .filter((name) => name.startsWith(SW_CACHE_PREFIX))
                .map((name) => caches.delete(name)),
        );
    } catch {
        // Nothing cached is better than a crash: the next login starts clean.
    }
}

/**
 * Forgets every page kept for offline use, ours and the service worker's.
 * Runs on logout and whenever pages of another user are found.
 */
export async function clearOfflineData(): Promise<void> {
    await Promise.all([pageCache.clear(), deleteServiceWorkerCaches()]);
}

const pageCache = new PageCache(dexieBackend, clearOfflineData);

/** The page Inertia has on screen, as its events report it. */
let currentPage: Page | null = null;

/** Visits rendered from the cache, by visit id, with when that page was cached. */
const cachedRenders = new Map<string, number>();

/**
 * What on screen still comes from a cache: {@link BASE_PROPS} until a full
 * response for the page lands, and each deferred prop filled from the cache
 * until its own request does. Empty means fresh.
 */
let staleProps = new Set<string>();

/** Visits that got a page back, until their `finish`. */
const succeededVisits = new Set<string>();

function readServiceWorkerCachedAt(): number | null {
    const content = document
        .querySelector(`meta[name="${SW_CACHED_AT_META}"]`)
        ?.getAttribute('content');
    const cachedAt = Number(content);

    return content && Number.isFinite(cachedAt) ? cachedAt : null;
}

function isLogout(visit: PendingVisit): boolean {
    return (
        visit.method === 'post' &&
        visit.url.pathname ===
            new URL(logout.url(), window.location.origin).pathname
    );
}

function isSamePage(a: Page, b: Page): boolean {
    return (
        a.component === b.component &&
        pathAndQuery(a.url) === pathAndQuery(b.url)
    );
}

function store(page: Page): void {
    const { userId } = pageOwner(page);

    if (
        userId === null ||
        userId !== pageCache.owner ||
        !shouldStorePage(page)
    ) {
        return;
    }

    void pageCache.put(storedPage(page, userId, Date.now()));
}

function markShownFromCache(page: Page, cachedAt: number): void {
    staleProps = new Set([BASE_PROPS]);
    showingCachedPage(page.url, cachedAt);
}

/**
 * The HTML came from the service worker's cache, so the page on screen is as
 * old as that copy. Swap in the page this cache keeps for the URL when it is
 * newer or carries the deferred props the HTML lacks, then ask the server.
 * Offline the reload fails and the cached page stays.
 */
async function revalidateServiceWorkerPage(
    page: Page,
    swCachedAt: number,
): Promise<void> {
    const owner = pageOwner(page);

    await pageCache.activate(owner.userId);

    if (owner.userId !== null && currentPage && isSamePage(currentPage, page)) {
        const key = pageCacheKey({ ...owner, userId: owner.userId }, page.url);
        const entry = pageCache.get(key);

        if (entry && entry.version !== page.version) {
            void pageCache.remove(key);
        } else if (
            entry &&
            (entry.cached_at >= swCachedAt || !shouldStorePage(page))
        ) {
            router.replace({
                component: entry.component,
                props: structuredClone(entry.props),
                preserveScroll: true,
                preserveState: true,
            });
            showingCachedPage(page.url, entry.cached_at);
        }
    }

    router.reload();
}

/**
 * Keeps the main views (see `page-cache.ts`) in IndexedDB once complete, and
 * renders the stored copy straight away on the next plain visit to one while
 * the real request runs: stale-while-revalidate. The fresh response always
 * replaces it, since Inertia only sends the request once the cached page is on
 * screen. Wiped on logout and whenever another user signs in.
 *
 * Silently does nothing where IndexedDB is missing (`withDb`).
 */
export function installOfflinePageCache(): void {
    const swCachedAt = readServiceWorkerCachedAt();

    window.addEventListener('offline', () => setBrowserOnline(false));
    window.addEventListener('online', () => {
        setBrowserOnline(true);

        if (staleProps.size > 0) {
            router.reload();
        }
    });

    router.on('before', (event) => {
        const { visit } = event.detail;

        if (isLogout(visit)) {
            void clearOfflineData();

            return;
        }

        const entry = cachedPageForVisit(visit, currentPage, pageCache);

        if (entry === null) {
            return;
        }

        // Inertia's instant visit: it renders this page, then sends the
        // request and applies the response over it (preserving state/scroll).
        visit.component = entry.component;
        visit.pageProps = structuredClone(entry.props);
        cachedRenders.set(visit.id, entry.cached_at);
    });

    router.on('navigate', (event) => {
        const { page, type, visitId } = event.detail;
        const cachedAt =
            visitId === undefined ? undefined : cachedRenders.get(visitId);

        currentPage = page;
        void pageCache.activate(pageOwner(page).userId);

        if (cachedAt !== undefined) {
            cachedRenders.delete(visitId as string);
            markShownFromCache(page, cachedAt);

            return;
        }

        if (type === 'initial' && swCachedAt !== null) {
            markShownFromCache(page, swCachedAt);
            void revalidateServiceWorkerPage(page, swCachedAt);

            return;
        }

        staleProps = new Set();
        showingFreshPage();

        if (type === 'initial') {
            store(page);
        }
    });

    router.on('clientVisit', (event) => {
        currentPage = event.detail.page;
    });

    router.on('beforeUpdate', (event) => {
        if (staleProps.size === 0 || currentPage === null) {
            return;
        }

        fillDeferredPropsFromShownPage(event.detail.page, currentPage).forEach(
            (key) => staleProps.add(key),
        );
    });

    router.on('success', (event) => {
        const { page, visitId } = event.detail;

        currentPage = page;
        setRequestFailed(false);

        if (visitId !== undefined) {
            succeededVisits.add(visitId);
        }
    });

    router.on('networkError', () => setRequestFailed(true));

    router.on('finish', (event) => {
        const { visit } = event.detail;

        // `completed` is also true after a network error, so only a visit
        // that reported `success` counts.
        if (!succeededVisits.delete(visit.id) || currentPage === null) {
            return;
        }

        if (visit.only.length === 0 && visit.except.length === 0) {
            staleProps.delete(BASE_PROPS);
        }

        visit.only.forEach((key) => staleProps.delete(key));

        if (staleProps.size > 0) {
            return;
        }

        showingFreshPage();
        store(currentPage);
    });
}
