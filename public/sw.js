/*
 * Whisper Money service worker: keeps the main views usable offline (read-only).
 *
 * - Hashed build assets (/build/assets/*): cache-first, bounded. Those of the
 *   main views are downloaded ahead of time, so a cached view opens offline even
 *   if its code was never needed online.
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
// Which filled views have been opened on this device, by path: cashflow writes
// its period in its URL once open. Unlike the pages, it outlives the purge after
// a write, as app.tsx's own copy does.
const SEEN_CACHE = `wm-seen-${CACHE_VERSION}`;
const CURRENT_CACHES = [ASSETS_CACHE, PAGES_CACHE, DATA_CACHE, SEEN_CACHE];

// One build is ~280 files; keep room for a few deploys. Eviction is by first
// download (FIFO), so an unchanged chunk may be refetched after many deploys.
const MAX_ASSET_ENTRIES = 1000;
// What a precache trims down to, so a whole build fits before the cap is hit.
const PRECACHE_ASSET_ENTRIES = 700;
const MAX_PAGE_ENTRIES = 50;
const MAX_DATA_ENTRIES = 200;
const CACHED_AT_HEADER = 'x-wm-cached-at';

const MAIN_VIEW_PATHS = [
    /^\/(dashboard|cashflow|forecast|transactions|accounts)\/?$/,
    /^\/accounts\/[^/]+\/?$/,
];

/**
 * The views app.tsx draws whole from its own copy (FILLABLE_COMPONENTS in
 * resources/js/lib/offline/page-cache.ts). Not /accounts/{id}: its chart asks
 * for figures that are not stored once mounted, so its skeletons do have
 * something to announce.
 */
const FILLED_VIEW_PATHS = /^\/(dashboard|cashflow|accounts)\/?$/;

const MANIFEST_URL = '/build/manifest.json';

/** The manifest entries of the app itself and of the MAIN_VIEW_PATHS pages. */
const MAIN_VIEW_ENTRIES =
    /^resources\/js\/(app|pages\/(dashboard|transactions\/index|(cashflow|forecast|Accounts)\/[^/]+))\.tsx$/;

const PRECACHE_BATCH_SIZE = 6;

const SIGN_IN_PATHS = /^\/(login|register|two-factor-challenge)(\/|$)/;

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
    // Job-status polls: an old "still running" answer offline would mislead.
    if (pathname.endsWith('/status')) {
        return true;
    }

    return EXCLUDED_DATA_PREFIXES.some(
        (prefix) => pathname === prefix || pathname.startsWith(`${prefix}/`),
    );
}

/** @param {Response} response */
function isStorable(response) {
    return response.status === 200 && !response.redirected;
}

/**
 * A page worth keeping: a real 200 HTML view, never a login page reached
 * through a redirect or an error.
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
 * The session is gone: whatever is cached belongs to someone who is no longer
 * signed in here.
 *
 * @param {Response} response
 */
function isSignedOut(response) {
    return response.status === 401 || response.status === 419;
}

/**
 * Whether the cached pages and JSON must go before this request: opening a
 * sign-in page (the next view may belong to someone else) or any write, which
 * makes what is cached stale. The request itself is never intercepted.
 *
 * @param {{ method: string, url: string, mode: string }} request
 * @param {string} origin
 */
function invalidatesUserCaches(request, origin) {
    const url = new URL(request.url);

    if (url.origin !== origin) {
        return false;
    }

    if (request.method !== 'GET' && request.method !== 'HEAD') {
        // Dev tooling such as /_boost/browser-logs posts on every JS error.
        return !url.pathname.startsWith('/_');
    }

    return request.mode === 'navigate' && SIGN_IN_PATHS.test(url.pathname);
}

/**
 * A reload (F5, location.reload() from session-expiry or crash recovery) must
 * reach the server; only fall back to the cache when it can't.
 *
 * @param {Request} request
 */
function isReload(request) {
    return request.cache === 'reload' || request.cache === 'no-cache';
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

/**
 * Keeps the skeletons that came rendered in the HTML out of sight: with a copy
 * of the view on the device, its figures replace them as soon as React mounts,
 * and showing both reads as a flash. React draws its own skeletons, unmarked,
 * if it turns out to need them.
 *
 * @param {string} html
 * @param {string} pathname
 */
function hideServerSkeletons(html, pathname) {
    if (!FILLED_VIEW_PATHS.test(pathname)) {
        return html;
    }

    // Every placeholder pulses, whether or not it uses the Skeleton component.
    // The page's JSON never matches: its quotes are escaped.
    const hidden = html.replace(
        /(\sclass="[^"]*)\banimate-pulse\b/g,
        '$1animate-pulse wm-hidden',
    );

    return hidden === html
        ? html
        : hidden.replace(
              '</head>',
              '<style>.wm-hidden{visibility:hidden}</style></head>',
          );
}

/** @param {string} html */
function isDevServerPage(html) {
    return html.includes('/@vite/client');
}

/** Drops every cached page and JSON response. */
async function purgeUserCaches() {
    await Promise.all([caches.delete(PAGES_CACHE), caches.delete(DATA_CACHE)]);
}

/**
 * Stores a response and drops the oldest entries (cache.keys() keeps insertion
 * order) above the cap.
 *
 * @param {Request | string} request
 * @param {Response} response
 * @param {string} cacheName
 * @param {number} maxEntries
 */
async function storeAndPrune(request, response, cacheName, maxEntries) {
    const cache = await caches.open(cacheName);

    await cache.put(request, response);

    const keys = await cache.keys();
    const overflow = keys.slice(0, Math.max(0, keys.length - maxEntries));

    await Promise.all(overflow.map((key) => cache.delete(key)));
}

/**
 * Runs a cache write after the response is sent; a full or blocked storage
 * never fails a request that the network answered.
 *
 * @param {FetchEvent} event
 * @param {() => Promise<unknown>} write
 */
function inBackground(event, write) {
    event.waitUntil(
        Promise.resolve()
            .then(write)
            .catch(() => {}),
    );
}

/**
 * @param {string} cacheName
 * @param {Request | string} request
 */
async function matchCached(cacheName, request) {
    try {
        return await caches.match(request, { cacheName });
    } catch {
        return undefined;
    }
}

/** @param {FetchEvent} event */
async function handleAsset(event) {
    const { request } = event;
    const cached = await matchCached(ASSETS_CACHE, request);

    if (cached) {
        return cached;
    }

    const response = await fetch(request);

    if (isStorable(response)) {
        const copy = response.clone();
        inBackground(event, () =>
            storeAndPrune(request, copy, ASSETS_CACHE, MAX_ASSET_ENTRIES),
        );
    }

    return response;
}

/**
 * The files the main views need to render: their chunks and CSS, and those of
 * everything they import. Lazy parts of a view (`import()`) count too, but not
 * the other pages, which app.tsx imports the same way.
 *
 * @param {Record<string, { file: string, css?: string[], imports?: string[], dynamicImports?: string[] }>} manifest
 * @returns {string[]} Paths, such as '/build/assets/app-Ab12Cd.js'.
 */
function mainViewAssets(manifest) {
    // A Set visits the keys added while it is being iterated, each one once.
    const keys = new Set(
        Object.keys(manifest).filter((key) => MAIN_VIEW_ENTRIES.test(key)),
    );
    const files = new Set();

    for (const key of keys) {
        const {
            file,
            css = [],
            imports = [],
            dynamicImports = [],
        } = manifest[key];
        const lazyParts = dynamicImports.filter(
            (name) => !name.startsWith('resources/js/pages/'),
        );

        [file, ...css].forEach((name) => files.add(`/build/${name}`));
        [...imports, ...lazyParts].forEach((name) => keys.add(name));
    }

    return [...files];
}

/**
 * Downloads the main views' assets that are not cached yet. Best-effort: with
 * no manifest it does nothing, and a file that fails is tried again next time.
 */
async function precacheMainViews() {
    const response = await fetch(MANIFEST_URL, { cache: 'no-cache' });

    if (!isStorableData(response)) {
        return;
    }

    const urls = mainViewAssets(await response.json());

    // A few at a time, to leave room for the page's own requests.
    for (let i = 0; i < urls.length; i += PRECACHE_BATCH_SIZE) {
        await Promise.allSettled(
            urls.slice(i, i + PRECACHE_BATCH_SIZE).map(precacheAsset),
        );
    }

    await pruneAssetsExcept(urls);
}

/**
 * Drops the oldest assets, but never the given ones: a file that no deploy
 * changes is among the oldest and still needed.
 *
 * @param {string[]} urls
 */
async function pruneAssetsExcept(urls) {
    const cache = await caches.open(ASSETS_CACHE);
    const keys = await cache.keys();
    const needed = new Set(urls);

    await Promise.all(
        keys
            .filter(({ url }) => !needed.has(new URL(url).pathname))
            .slice(0, Math.max(0, keys.length - PRECACHE_ASSET_ENTRIES))
            .map((key) => cache.delete(key)),
    );
}

/** @param {string} url */
async function precacheAsset(url) {
    if (await matchCached(ASSETS_CACHE, url)) {
        return;
    }

    const response = await fetch(url);

    if (isStorable(response)) {
        await (await caches.open(ASSETS_CACHE)).put(url, response);
    }
}

/**
 * The first precache, for the page that installed this worker. Skipped when no
 * main view is open: a visitor of the landing page doesn't need the app.
 */
async function precacheForOpenMainView() {
    const windows = await self.clients.matchAll({ type: 'window' });

    if (windows.some(({ url }) => isMainViewPath(new URL(url).pathname))) {
        await precacheMainViews();
    }
}

/**
 * Keeps a good page, stamped with the time it was cached. A signed-out answer
 * purges every cached page and JSON response. A redirect, a 403/404 or a dev
 * server page drops the stored copy of that URL (the last one so a built page
 * never shadows `composer run dev`); a 5xx keeps it.
 *
 * A fresh page is also when a new deploy (or a logout, which empties the caches)
 * is noticed: this file doesn't change with each build, so the worker is not
 * reinstalled.
 *
 * @param {string} url
 * @param {Response} response
 */
async function storePage(url, response) {
    if (isSignedOut(response)) {
        await purgeUserCaches();

        return;
    }

    const isGone =
        response.type === 'opaqueredirect' ||
        response.redirected ||
        response.status === 403 ||
        response.status === 404;

    if (!isGone && !isStorablePage(response)) {
        return;
    }

    const html = isGone ? null : await response.text();

    if (html === null || isDevServerPage(html)) {
        await (await caches.open(PAGES_CACHE)).delete(url);

        return;
    }

    const headers = new Headers(response.headers);
    headers.set(CACHED_AT_HEADER, String(Date.now()));
    await storeAndPrune(
        url,
        new Response(html, { status: 200, headers }),
        PAGES_CACHE,
        MAX_PAGE_ENTRIES,
    );

    const { pathname } = new URL(url);

    if (FILLED_VIEW_PATHS.test(pathname)) {
        await storeAndPrune(
            pathname,
            new Response(''),
            SEEN_CACHE,
            MAX_PAGE_ENTRIES,
        );
    }

    await precacheMainViews();
}

/** @param {FetchEvent} event */
async function fetchAndStorePage(event) {
    const response = await fetch(event.request);
    const copy = response.clone();

    inBackground(event, () => storePage(event.request.url, copy));

    return response;
}

/**
 * @param {Response} cached
 * @param {string} pathname
 */
async function withCachedAtMarker(cached, pathname) {
    const cachedAt = Number(cached.headers.get(CACHED_AT_HEADER)) || 0;
    const headers = new Headers(cached.headers);
    headers.delete(CACHED_AT_HEADER);

    const html = hideServerSkeletons(await cached.text(), pathname);

    return new Response(insertCachedAtMarker(html, cachedAt), {
        status: 200,
        headers,
    });
}

/**
 * A page from the network that was opened here before: a reload, or the first
 * entry after a write dropped its cached HTML.
 *
 * @param {Response} response
 * @param {string} pathname
 */
async function withoutServerSkeletons(response, pathname) {
    if (!isStorablePage(response) || !FILLED_VIEW_PATHS.test(pathname)) {
        return response;
    }

    return new Response(hideServerSkeletons(await response.text(), pathname), {
        status: 200,
        headers: response.headers,
    });
}

/** @param {FetchEvent} event */
async function handlePage(event) {
    const { request } = event;
    const { pathname } = new URL(request.url);
    const [cached, seen] = await Promise.all([
        matchCached(PAGES_CACHE, request.url),
        matchCached(SEEN_CACHE, pathname),
    ]);
    const fetchPage = async () => {
        const response = await fetchAndStorePage(event);

        return seen ? withoutServerSkeletons(response, pathname) : response;
    };

    if (!cached) {
        return fetchPage();
    }

    if (isReload(request)) {
        try {
            return await fetchPage();
        } catch {
            return withCachedAtMarker(cached, pathname);
        }
    }

    inBackground(event, () => fetchAndStorePage(event));

    return withCachedAtMarker(cached, pathname);
}

/** @param {FetchEvent} event */
async function handleData(event) {
    const { request } = event;
    let response;

    try {
        response = await fetch(request);
    } catch (error) {
        const cached = await matchCached(DATA_CACHE, request);

        if (cached) {
            return cached;
        }

        throw error;
    }

    if (isSignedOut(response)) {
        inBackground(event, purgeUserCaches);
    } else if (isStorableData(response)) {
        // Dated, so a page answered with it later can tell how old it is.
        const headers = new Headers(response.headers);
        headers.set(CACHED_AT_HEADER, String(Date.now()));
        const copy = new Response(response.clone().body, {
            status: 200,
            headers,
        });
        inBackground(event, () =>
            storeAndPrune(request, copy, DATA_CACHE, MAX_DATA_ENTRIES),
        );
    }

    return response;
}

const HANDLERS = {
    asset: handleAsset,
    page: handlePage,
    data: handleData,
};

/** Deletes every cache this version doesn't use, 'whisper-money-v1' included. */
async function deleteOldCaches() {
    const cacheNames = await caches.keys();

    await Promise.all(
        cacheNames
            .filter((name) => !CURRENT_CACHES.includes(name))
            .map((name) => caches.delete(name)),
    );
}

if (
    typeof ServiceWorkerGlobalScope !== 'undefined' &&
    self instanceof ServiceWorkerGlobalScope
) {
    self.addEventListener('install', () => {
        self.skipWaiting();
    });

    self.addEventListener('activate', (event) => {
        const claimed = deleteOldCaches().then(() => self.clients.claim());

        event.waitUntil(claimed);
        // Not in waitUntil: page requests wait until activation ends. If the
        // browser stops the worker halfway, the next main view resumes it.
        claimed.then(precacheForOpenMainView).catch(() => {});
    });

    self.addEventListener('fetch', (event) => {
        // A write made offline never reaches the server, so nothing went stale.
        if (
            self.navigator.onLine &&
            invalidatesUserCaches(event.request, self.location.origin)
        ) {
            event.waitUntil(purgeUserCaches().catch(() => {}));
        }

        const route = routeRequest(event.request, self.location.origin);

        if (route) {
            event.respondWith(HANDLERS[route](event));
        }
    });
}
