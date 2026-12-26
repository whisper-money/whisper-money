/*
 * Whisper Money service worker: keeps the main views usable offline (read-only).
 *
 * - Hashed build assets (/build/assets/*): cache-first, bounded.
 * - Navigations to the main views: answered from the cache at once (marked with
 *   <meta name="wm-sw-cached-at">) and refreshed in the background.
 * - Same-origin JSON GETs (widget data, transaction lists…): network-first,
 *   falling back to the last good copy when offline.
 *
 * Contracts with the frontend: every cache is named `wm-*` (logout deletes them
 * all), and anything carrying an X-Inertia header is left alone.
 *
 * The decision logic is kept in plain functions so tests/js/service-worker.test.ts
 * can exercise it; the listeners are only attached inside a real worker scope.
 */

const CACHE_VERSION = 'v2';
const ASSETS_CACHE = `wm-assets-${CACHE_VERSION}`;
const PAGES_CACHE = `wm-pages-${CACHE_VERSION}`;
const DATA_CACHE = `wm-data-${CACHE_VERSION}`;
const CURRENT_CACHES = [ASSETS_CACHE, PAGES_CACHE, DATA_CACHE];

const MAX_ASSET_ENTRIES = 200;
const MAX_DATA_ENTRIES = 200;
const CACHED_AT_HEADER = 'x-wm-cached-at';

const MAIN_VIEW_PATHS = [
    /^\/(dashboard|cashflow|forecast|transactions|accounts)\/?$/,
    /^\/accounts\/[^/]+\/?$/,
];

const EXCLUDED_DATA_PREFIXES = [
    '/admin',
    '/login',
    '/logout',
    '/register',
    '/forgot-password',
    '/reset-password',
    '/two-factor',
    '/user',
    '/email',
    '/settings',
    '/billing',
    '/subscribe',
    '/checkout',
    '/stripe',
    '/webhooks',
    '/oauth',
    '/broadcasting',
    '/sanctum',
];

/**
 * Decides who answers a request: 'asset', 'page', 'data' or null (the network,
 * untouched).
 *
 * @param {{ method: string, url: string, mode: string, destination: string, headers: Headers }} request
 * @param {string} origin The worker's own origin.
 * @returns {'asset' | 'page' | 'data' | null}
 */
function routeRequest(request, origin) {
    if (request.method !== 'GET') {
        return null;
    }

    const url = new URL(request.url);

    if (url.origin !== origin || request.headers.has('X-Inertia')) {
        return null;
    }

    if (url.pathname.startsWith('/build/assets/')) {
        return 'asset';
    }

    if (request.mode === 'navigate') {
        return isMainViewPath(url.pathname) ? 'page' : null;
    }

    // Only fetch()/XHR calls: images, scripts, styles and the like keep their
    // usual HTTP caching.
    if (request.destination !== '' || isExcludedDataPath(url.pathname)) {
        return null;
    }

    return 'data';
}

/** @param {string} pathname */
function isMainViewPath(pathname) {
    return MAIN_VIEW_PATHS.some((pattern) => pattern.test(pathname));
}

/** @param {string} pathname */
function isExcludedDataPath(pathname) {
    return EXCLUDED_DATA_PREFIXES.some(
        (prefix) => pathname === prefix || pathname.startsWith(`${prefix}/`),
    );
}

/** @param {Response} response */
function isStorable(response) {
    return (
        response.status === 200 &&
        !response.redirected &&
        !/no-store/i.test(response.headers.get('Cache-Control') || '')
    );
}

/**
 * A page worth keeping: a real 200 HTML view, never a login page reached
 * through a redirect, an error, or a dev page served by the Vite dev server.
 *
 * @param {Response} response
 */
function isStorablePage(response) {
    return (
        isStorable(response) &&
        (response.headers.get('Content-Type') || '').includes('text/html')
    );
}

/** @param {Response} response */
function isStorableData(response) {
    return (
        isStorable(response) &&
        (response.headers.get('Content-Type') || '').includes('json')
    );
}

/**
 * Puts the staleness marker right after the opening <head> tag.
 *
 * @param {string} html
 * @param {number} cachedAt Epoch ms when the page was cached.
 */
function insertCachedAtMarker(html, cachedAt) {
    return html.replace(
        /<head(\s[^>]*)?>/i,
        (head) => `${head}<meta name="wm-sw-cached-at" content="${cachedAt}">`,
    );
}

/** @param {string} html */
function isDevServerPage(html) {
    return html.includes('/@vite/client');
}

/**
 * Deletes the oldest entries (cache.keys() keeps insertion order) above the cap.
 *
 * @param {Cache} cache
 * @param {number} maxEntries
 */
async function pruneCache(cache, maxEntries) {
    const keys = await cache.keys();
    const overflow = keys.slice(0, Math.max(0, keys.length - maxEntries));

    await Promise.all(overflow.map((request) => cache.delete(request)));
}

/**
 * @param {Request} request
 * @param {Response} response
 * @param {string} cacheName
 * @param {number} maxEntries
 */
async function storeAndPrune(request, response, cacheName, maxEntries) {
    const cache = await caches.open(cacheName);

    // Re-inserting moves the entry to the end, so pruning drops the least recent.
    await cache.delete(request);
    await cache.put(request, response);
    await pruneCache(cache, maxEntries);
}

/** @param {Request} request */
async function handleAsset(request) {
    const cached = await caches.match(request, { cacheName: ASSETS_CACHE });

    if (cached) {
        return cached;
    }

    const response = await fetch(request);

    if (isStorable(response)) {
        await storeAndPrune(
            request,
            response.clone(),
            ASSETS_CACHE,
            MAX_ASSET_ENTRIES,
        );
    }

    return response;
}

/**
 * Fetches a main view and, when it is a good page, stores it stamped with the
 * time it was cached. A redirect or an auth error drops the stored copy, so a
 * logged-out user is never shown the last account's page again.
 *
 * @param {Request} request
 */
async function fetchAndStorePage(request) {
    const response = await fetch(request);
    const cache = await caches.open(PAGES_CACHE);

    if (!isStorablePage(response)) {
        if (
            response.type === 'opaqueredirect' ||
            response.redirected ||
            [401, 403, 404, 419].includes(response.status)
        ) {
            await cache.delete(request.url);
        }

        return response;
    }

    const html = await response.clone().text();

    if (!isDevServerPage(html)) {
        const headers = new Headers(response.headers);
        headers.set(CACHED_AT_HEADER, String(Date.now()));
        await cache.put(
            request.url,
            new Response(html, { status: 200, headers }),
        );
    }

    return response;
}

/**
 * @param {FetchEvent} event
 */
async function handlePage(event) {
    const { request } = event;
    const cache = await caches.open(PAGES_CACHE);
    const cached = await cache.match(request.url);

    if (!cached) {
        return fetchAndStorePage(request);
    }

    event.waitUntil(fetchAndStorePage(request).catch(() => {}));

    const cachedAt = Number(cached.headers.get(CACHED_AT_HEADER)) || Date.now();
    const headers = new Headers(cached.headers);
    headers.delete(CACHED_AT_HEADER);

    return new Response(insertCachedAtMarker(await cached.text(), cachedAt), {
        status: 200,
        headers,
    });
}

/** @param {Request} request */
async function handleData(request) {
    try {
        const response = await fetch(request);

        if (isStorableData(response)) {
            await storeAndPrune(
                request,
                response.clone(),
                DATA_CACHE,
                MAX_DATA_ENTRIES,
            );
        }

        return response;
    } catch (error) {
        const cached = await caches.match(request, { cacheName: DATA_CACHE });

        if (cached) {
            return cached;
        }

        throw error;
    }
}

const HANDLERS = {
    asset: (event) => handleAsset(event.request),
    page: (event) => handlePage(event),
    data: (event) => handleData(event.request),
};

if (
    typeof ServiceWorkerGlobalScope !== 'undefined' &&
    self instanceof ServiceWorkerGlobalScope
) {
    self.addEventListener('install', () => {
        self.skipWaiting();
    });

    self.addEventListener('activate', (event) => {
        event.waitUntil(
            caches
                .keys()
                .then((cacheNames) =>
                    Promise.all(
                        cacheNames
                            .filter((name) => !CURRENT_CACHES.includes(name))
                            .map((name) => caches.delete(name)),
                    ),
                )
                .then(() => self.clients.claim()),
        );
    });

    self.addEventListener('fetch', (event) => {
        const route = routeRequest(event.request, self.location.origin);

        if (route) {
            event.respondWith(HANDLERS[route](event));
        }
    });
}
