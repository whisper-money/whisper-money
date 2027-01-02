import { logout } from '@/routes';
import type { Page, PendingVisit } from '@inertiajs/core';
import { router } from '@inertiajs/react';
import axios, { type InternalAxiosRequestConfig } from 'axios';
import { db, withDb } from '../dexie-db';
import { isLeavingPage, reloadPage } from '../leave-page';
import { isUserWrite } from '../offline-write-guard';
import { announceCopyReplaced, announcePageRefreshed } from '../page-refresh';
import { readStoredValue, writeStoredValue } from '../safe-storage';
import { wasUnattended } from '../unattended-requests';
import {
    isServerDown,
    pathAndQuery,
    setBrowserOnline,
    setRequestFailed,
    showingCachedPage,
    showingFreshPage,
} from './offline-status';
import {
    cachedPageForVisit,
    completeCachedHtmlProps,
    currencyOf,
    describesSameData,
    fillDeferredPropsFromShownPage,
    isKeptView,
    isPlainPageVisit,
    JSON_COMPONENT,
    OFFLINE_COMPONENT,
    PageCache,
    pageCacheKey,
    pageOwner,
    propsToDraw,
    SESSION_KEY,
    sessionEntry,
    shouldStorePage,
    storedPage,
    withoutDismissibleNotices,
    type CachedPage,
    type PageCacheBackend,
} from './page-cache';
import { isUserEditing, watchUserEditing } from './unsaved-input';

/**
 * Inserted by the service worker (public/sw.js) right after `<head>` when it
 * answers a navigation from its cache: when that HTML was cached, epoch ms.
 */
const SW_CACHED_AT_META = 'wm-sw-cached-at';

/**
 * Inserted by the service worker when it answers with the app shell, the
 * {@link OFFLINE_COMPONENT} page without a user: `offline`, or `slow` when the
 * server is there but does not answer.
 */
const SW_SHELL_META = 'wm-sw-shell';

/** Every Cache API cache the service worker creates starts with this. */
const SW_CACHE_PREFIX = 'wm-';

/** The service worker's cache of HTML pages (`wm-pages-<version>`). */
const SW_PAGES_CACHE_PREFIX = 'wm-pages-';

/** How long the first render may wait for IndexedDB before going without it. */
const FIRST_RENDER_WAIT_MS = 150;

/** The same when there is nothing else to draw: a stuck one never answers. */
const DEVICE_WAIT_MS = 5_000;

/**
 * JSON always asked for up to today, so its URL is another one tomorrow:
 * yesterday's answer is still the last data.
 */
const UP_TO_TODAY_PATHS =
    /^\/api\/dashboard\/account\/[^/]+\/(daily-)?balance-evolution$/;

/** Marks the page's own (non-deferred) props as stale in {@link staleProps}. */
const BASE_PROPS = '*';

/**
 * Pages that draw the user's money and may be refreshed under them. Not the
 * rest: some hold a form or a step half done, and some act on being asked for.
 */
const REFRESHABLE_COMPONENTS = new Set([
    'dashboard',
    'cashflow/index',
    'forecast/index',
    'transactions/index',
    'Accounts/Index',
    'Accounts/Show',
    'budgets/index',
    'budgets/show',
    'savings-goals/show',
]);

const dexieBackend: PageCacheBackend = {
    loadForUser: (userId) =>
        withDb(
            () =>
                db.inertia_pages
                    .where('key')
                    .startsWith(`${userId}:`)
                    .toArray(),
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

async function deleteServiceWorkerCaches(prefix: string): Promise<void> {
    try {
        if (typeof caches === 'undefined') {
            return;
        }

        const names = await caches.keys();

        await Promise.all(
            names
                .filter((name) => name.startsWith(prefix))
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
    storedSession = '';

    await Promise.all([
        pageCache.clear(),
        deleteServiceWorkerCaches(SW_CACHE_PREFIX),
    ]);
}

const pageCache = new PageCache(dexieBackend, clearOfflineData);

interface TrackedVisit {
    url: URL;
    method: PendingVisit['method'];
    async: boolean;
    /** No `only`/`except`: the response carries the whole page. */
    full: boolean;
    /** Inertia's own request for a group of deferred props. */
    deferred: boolean;
    only: string[];
    /** Epoch ms: what the server learned later may not be in the response. */
    startedAt: number;
}

/** The page Inertia has on screen, as its events report it. */
let currentPage: Page | null = null;

/** The URL the page on screen was loaded from, before any client-side rewrite. */
let loadedUrl: string | null = null;

/** Visits in flight, by id, until their `success` or `finish`. */
const visits = new Map<string, TrackedVisit>();

/** Visits rendered from the cache, by visit id, with when that page was cached. */
const cachedRenders = new Map<string, number>();

/**
 * Cached pages shown in this tab and not refreshed yet, by path and query, so
 * going back to one in history still says how old it is.
 */
const cachedOnScreen = new Map<string, number>();

/**
 * What on screen still comes from a cache: {@link BASE_PROPS} until a full
 * response for the page lands, and each deferred prop filled from the cache
 * until its own request does. Empty means fresh.
 */
let staleProps = new Set<string>();

/**
 * The page on screen was drawn from a copy and no full response has landed
 * since. Unlike {@link staleProps}, not for a fresh page being refreshed.
 */
let isCopyOnScreen = false;

/** When the page on screen was asked for to the server, epoch ms. */
let requestedAt = Date.now();

/** The same for each page seen in this tab, by path and query. */
const requestedAtByUrl = new Map<string, number>();

/** When {@link refreshShownPage} last heard that the server has news. */
let newsAt = 0;

let isFirstNavigate = true;

/**
 * What {@link fillInitialPage} put on the initial page before React mounted:
 * how old that copy is, and which props came from it.
 */
let initialFill: { cachedAt: number; props: string[] } | null = null;

/**
 * The page on screen was opened from the device by {@link openFromDevice} and
 * the server has not answered anything since.
 */
let isAwaitingServer = false;

/**
 * What {@link openFromDevice} was asked for, if it opened another copy: every
 * refresh asks for it until it lands or the user goes somewhere else.
 */
let requestedUrl: string | null = null;

/** The last session stored, to write it again only when it changes. */
let storedSession = '';

interface Refresh {
    /** Asked for by {@link refreshShownPage}: the user did nothing, so it may not show. */
    isNews: boolean;
    /** Cancels its request while one is in flight. */
    cancel: (() => void) | null;
    /** The visit that drew the copy, while its own request is the refresh. */
    openingVisitId?: string;
    /** Answered, maybe without the user's last save: to be asked for again. */
    missedSave?: boolean;
    stopWatching: () => void;
}

/**
 * The refresh of the page on screen, by {@link revalidate} or by the visit that
 * drew it from its copy, until it is done or the user leaves the page. A save
 * meanwhile does not count as one, though it brings fresh props: Inertia keeps
 * the page mounted, with what it copied into state.
 */
let refresh: Refresh | null = null;

/** The user's writes sent through axios or `fetch` and not answered yet. */
let savesInFlight = 0;

/** When this tab last saved something: both when sent and when answered. */
let lastWriteAt = 0;

/** The same for every tab, kept as the copies outlive this one. */
const LAST_WRITE_KEY = 'last-write-at';

/** Set once a deploy's full load has been started, so it starts only once. */
let reloadingForDeploy = false;

function readMeta(name: string): string | null | undefined {
    return document
        .querySelector(`meta[name="${name}"]`)
        ?.getAttribute('content');
}

function readServiceWorkerCachedAt(): number | null {
    const content = readMeta(SW_CACHED_AT_META);
    const cachedAt = Number(content);

    return content && Number.isFinite(cachedAt) ? cachedAt : null;
}

function pathname(url: string | URL): string {
    return new URL(url, window.location.origin).pathname;
}

function isLogout(visit: PendingVisit): boolean {
    return (
        visit.method === 'post' && visit.url.pathname === pathname(logout.url())
    );
}

function store(page: Page): void {
    const { userId } = pageOwner(page);

    if (
        userId === null ||
        userId !== pageCache.owner ||
        page.component === OFFLINE_COMPONENT
    ) {
        return;
    }

    storeSession(page, userId);

    if (!shouldStorePage(page)) {
        return;
    }

    // Not now: the user may have saved something since it was asked for.
    const entry = storedPage(page, userId, urlToStore(page), requestedAt);

    void pageCache.put(entry);
    announceStoredPage(entry);
}

/** Keeps what a start without the server needs besides the pages. */
function storeSession(page: Page, userId: string): void {
    const entry = sessionEntry(page, userId, Date.now());
    const session = JSON.stringify([entry.version, entry.props]);

    if (session !== storedSession) {
        storedSession = session;
        void dexieBackend.put(entry);
    }
}

/** Tells the service worker what it can count on to open the app by itself. */
function announceStoredPage({ url, version }: CachedPage): void {
    void navigator.serviceWorker?.ready.then(({ active }) =>
        active?.postMessage({
            type: 'page-stored',
            path: pathname(url),
            version,
        }),
    );
}

/** Asks the browser not to evict the copies of an installed app. */
function keepStorage(): void {
    // Not in a tab: some browsers would ask the user.
    if (window.matchMedia?.('(display-mode: standalone)').matches) {
        void navigator.storage?.persist?.().catch(() => {});
    }
}

/**
 * Whether an entry may be drawn by the code running. One from another deploy
 * only when there is nothing better: see {@link cachedPageForVisit}.
 */
function isUsable(entry: CachedPage, version: string | null): boolean {
    return entry.version === version || !navigator.onLine || isAwaitingServer;
}

/**
 * The URL the page was loaded from, unless that one asked for a view the user
 * has since moved away from: a month's URL never keeps another month.
 */
function urlToStore(page: Page): string {
    return loadedUrl === null || loadedUrl.includes('?') ? page.url : loadedUrl;
}

/**
 * The last answer of `url` kept for the user on screen by {@link storeJson},
 * usable by this version of the app and in their currency. Nothing on the
 * server, where no page is ever on screen.
 */
export function cachedJson(
    url: string,
): { answer: unknown; cachedAt: number } | undefined {
    if (currentPage === null) {
        return undefined;
    }

    const entry =
        pageCache.entryFor(currentPage, url) ??
        (UP_TO_TODAY_PATHS.test(pathname(url))
            ? pageCache.newestAnswer(currentPage, url)
            : undefined);

    return entry !== undefined &&
        isUsable(entry, currentPage.version) &&
        entry.props.currency === currencyOf(currentPage)
        ? { answer: entry.props.answer, cachedAt: entry.cached_at }
        : undefined;
}

/**
 * Keeps the JSON a page asked for after mounting, so the page can draw it on
 * its first render next time, as it does its own stored props.
 */
export function storeJson(url: string, answer: unknown): void {
    if (currentPage === null) {
        return;
    }

    const owner = pageOwner(currentPage);

    if (owner.userId === null) {
        return;
    }

    void pageCache.put({
        key: pageCacheKey({ ...owner, userId: owner.userId }, url),
        user_id: owner.userId,
        component: JSON_COMPONENT,
        props: {
            answer,
            currency: currencyOf(currentPage),
        } as unknown as CachedPage['props'],
        url,
        version: currentPage.version,
        cached_at: Date.now(),
    });
}

function markShownFromCache(
    page: Page,
    cachedAt: number,
    props: string[] = [BASE_PROPS],
): void {
    staleProps = new Set(props);
    isCopyOnScreen = staleProps.has(BASE_PROPS);
    cachedOnScreen.set(pathAndQuery(page.url), cachedAt);
    showingCachedPage(page.url, cachedAt);
}

function markFresh(page: Page): void {
    staleProps = new Set();
    isCopyOnScreen = false;
    requestedAtByUrl.set(pathAndQuery(page.url), requestedAt);
    cachedOnScreen.delete(pathAndQuery(page.url));

    if (loadedUrl !== null) {
        cachedOnScreen.delete(pathAndQuery(loadedUrl));
    }

    showingFreshPage();
}

/**
 * Asks the server for the page on screen. A full, synchronous visit rather
 * than `router.reload()`: a 409 after a deploy reloads the app, which Inertia
 * skips for async visits. The page stays mounted, with its filters, selection
 * and scroll, and hears of it through `useCopyReplaced()`; it starts over only
 * for another month or filter than the copy's ({@link requestedUrl}). Offline
 * it fails quietly (failed-navigation-toast).
 *
 * Never under something the user is typing: it waits until they are done, and
 * a request already in flight when they start is dropped and sent again then.
 */
function revalidate(isNews = false): void {
    dropRefresh();
    refresh = {
        isNews,
        cancel: null,
        stopWatching: watchUserEditing(advanceRefresh),
    };
    advanceRefresh();
}

/**
 * Takes the request of the visit that just drew a copy for its refresh, so it
 * too waits for what the user is typing and is repeated if another cuts it.
 */
function adoptOpeningVisit(id: string): void {
    refresh = {
        isNews: false,
        cancel: () => {
            if (visits.has(id)) {
                router.cancelAll({ async: false, prefetch: false });
            }
        },
        openingVisitId: id,
        stopWatching: watchUserEditing(advanceRefresh),
    };
}

/**
 * The server has news for the page on screen (its banks were synced): asks for
 * it again without remounting, so filters, scroll and whatever is half done
 * stay. What the page does not draw from its props hears of it through
 * `usePageRefreshed()`.
 *
 * Until the answer lands the page counts as cached, which keeps its deferred
 * figures on screen instead of their skeletons, and a failure quiet.
 *
 * Pages on their way, or in history, catch up with the news when shown.
 */
export function refreshShownPage(): void {
    newsAt = Date.now();
    // Prefetched a moment ago, without the news.
    router.flushAll();
    refreshWithNews();
}

/** Refreshes the page on screen if it was asked for before `changedAt`. */
function catchUpWith(changedAt: number): void {
    if (requestedAt < changedAt) {
        refreshWithNews();
    }
}

function refreshWithNews(): void {
    if (
        currentPage === null ||
        !REFRESHABLE_COMPONENTS.has(currentPage.component)
    ) {
        return;
    }

    revalidate(true);
}

function dropRefresh(): void {
    const dropped = refresh;

    // First: cancelling finishes the visit, which advances the refresh.
    refresh = null;
    dropped?.stopWatching();
    dropped?.cancel?.();
}

function advanceRefresh(): void {
    const current = refresh;

    if (current === null) {
        return;
    }

    if (isUserEditing()) {
        const { cancel } = current;
        current.cancel = null;
        cancel?.();

        return;
    }

    // Ours would abort another page visit, and bring back what a save through
    // axios is still changing.
    if (current.cancel !== null || isPageVisitInFlight() || savesInFlight > 0) {
        return;
    }

    const page = currentPage;
    const wasFresh = staleProps.size === 0 && page !== null;
    let succeeded = false;

    if (wasFresh) {
        markShownFromCache(page, requestedAt);
        isCopyOnScreen = false;
    }

    const wasCopy = isCopyOnScreen;
    const preserveState = requestedUrl === null;
    current.openingVisitId = undefined;
    current.missedSave = false;

    router.visit(requestedUrl ?? window.location.href, {
        preserveScroll: true,
        preserveState,
        replace: true,
        onCancelToken: ({ cancel }) => {
            current.cancel = cancel;
        },
        onSuccess: ({ props }) => {
            if (current.missedSave) {
                return;
            }

            succeeded = true;

            if (preserveState && (current.isNews || !wasCopy)) {
                announcePageRefreshed(props, wasCopy);
            }
        },
        onFinish: ({ cancelled, interrupted }) => {
            current.cancel = null;

            // It is as fresh as it was: nothing to warn about, nor to remount
            // the page for once the connection is back.
            if (wasFresh && !succeeded) {
                staleProps = new Set();
                cachedOnScreen.delete(pathAndQuery(page.url));
                showingFreshPage();
            }

            if (
                !cancelled &&
                !interrupted &&
                !current.missedSave &&
                refresh === current
            ) {
                dropRefresh();
            }
        },
    });
}

/**
 * A click on a prefetched link that fails or is abandoned gets no event at all,
 * so it would look in flight for good and hold back every refresh.
 */
function forgetPageVisits(): void {
    visits.forEach(({ async, method }, id) => {
        if (!async && method === 'get') {
            visits.delete(id);
        }
    });
}

function isPageVisitInFlight(): boolean {
    return [...visits.values()].some((visit) => !visit.async);
}

/**
 * Whether what was asked for at `askedAt` may have been answered without the
 * user's last save, still on its way then.
 */
function mayMissSave(askedAt: number): boolean {
    return savesInFlight > 0 || lastWriteAt >= askedAt;
}

function markWrite(): void {
    lastWriteAt = Date.now();
    writeStoredValue(LAST_WRITE_KEY, String(lastWriteAt));
    // Prefetched a moment ago, without the change.
    router.flushAll();
}

function countSave(change: 1 | -1): void {
    savesInFlight += change;
    markWrite();

    if (change === -1) {
        // Later: the caller first puts the answer on screen.
        window.setTimeout(advanceRefresh);
    }
}

function trackFetchSaves(): void {
    const originalFetch = window.fetch;

    window.fetch = async (input, init) => {
        const request = input instanceof Request ? input : null;
        const method = init?.method ?? request?.method ?? 'get';

        if (!isUserWrite(method, request?.url ?? String(input))) {
            return originalFetch(input, init);
        }

        countSave(1);

        try {
            return await originalFetch(input, init);
        } finally {
            countSave(-1);
        }
    };
}

function trackAxiosSaves(): void {
    const count = (
        config: InternalAxiosRequestConfig | undefined,
        change: 1 | -1,
    ) => {
        if (
            config !== undefined &&
            isUserWrite(config.method ?? 'get', axios.getUri(config))
        ) {
            countSave(change);
        }
    };
    const settle = (config: InternalAxiosRequestConfig | undefined) =>
        count(config, -1);

    axios.interceptors.request.use((config) => {
        count(config, 1);

        return config;
    });
    axios.interceptors.response.use(
        (response) => {
            settle(response.config);

            return response;
        },
        (error) => {
            settle(error.config);

            return Promise.reject(error);
        },
    );
}

/** The stored copy of a page, if this version of the app can use it. */
function usableEntry(page: Page): CachedPage | undefined {
    const entry = pageCache.entryFor(page, page.url);

    return entry?.component === page.component && isUsable(entry, page.version)
        ? entry
        : undefined;
}

/** Whoever was last signed in, once their pages are loaded. */
function restoreSession(): Promise<CachedPage | undefined> {
    const restored = withDb(async () => {
        const session = await db.inertia_pages.get(SESSION_KEY);

        if (session !== undefined) {
            await pageCache.activate(session.user_id);
        }

        return session;
    }, undefined);

    return Promise.race([
        restored,
        new Promise<undefined>((resolve) => {
            window.setTimeout(() => resolve(undefined), DEVICE_WAIT_MS);
        }),
    ]);
}

/**
 * The page to start the app with. When the service worker had no answer from
 * the server it opens the app shell, which has no user: this puts in its place
 * the copy of the view that was asked for, with the session it was seen in, or
 * leaves the shell's own page saying that there is none. Any other page is
 * returned as it came.
 */
export async function openFromDevice(page: Page | null): Promise<Page | null> {
    const reason = readMeta(SW_SHELL_META);

    if (page === null || !reason) {
        return page;
    }

    const url = pathAndQuery(window.location.href);
    const session = await restoreSession();
    const shell: Page = {
        ...page,
        url,
        // The server would leave out what the shell says it has: translations
        // and lists that are older than it, or of nobody.
        onceProps: undefined,
        props: { ...page.props, ...session?.props } as Page['props'],
    };

    // The shell comes in the language of a guest.
    if (typeof shell.props.locale === 'string') {
        document.documentElement.lang = shell.props.locale;
    }

    const entry = pageCache.bestEntryFor(shell, url);

    if (entry !== undefined) {
        isAwaitingServer = true;
        initialFill = { cachedAt: entry.cached_at, props: [BASE_PROPS] };

        if (entry.url !== url) {
            requestedUrl = url;
            // Inertia takes a page with another URL for a visit of its own.
            window.history.replaceState(null, '', entry.url);
        }

        return {
            ...shell,
            component: entry.component,
            url: entry.url,
            props: propsToDraw(entry, shell.props) as Page['props'],
        };
    }

    if (reason === 'slow') {
        // Nothing to show meanwhile: a reload waits for the server.
        navigator.serviceWorker?.controller?.postMessage({
            type: 'page-missing',
            path: pathname(url),
        });
        reloadPage();

        return new Promise(() => {});
    }

    setRequestFailed(true);

    return {
        ...shell,
        props: {
            ...shell.props,
            views: pageCache.keptViews(shell),
        } as unknown as Page['props'],
    };
}

/**
 * Opens the page that says a screen needs a connection, with the ones that do
 * not, instead of a visit that could only fail. Returns false to stop it.
 */
function openOfflinePage(visit: PendingVisit): false | void {
    const page = currentPage;

    if (
        page === null ||
        navigator.onLine ||
        !isPlainPageVisit(visit) ||
        pathAndQuery(visit.url) === pathAndQuery(page.url) ||
        // Our own refresh of the copy standing in for it, which stays.
        pathAndQuery(visit.url) === requestedUrl
    ) {
        return;
    }

    visits.delete(visit.id);
    router.push({
        component: OFFLINE_COMPONENT,
        url: pathAndQuery(visit.url),
        props: (current) => ({
            ...current,
            views: pageCache.keptViews(page),
        }),
    });

    return false;
}

/**
 * Drops the copy on screen after it crashed the page, so that opening the view
 * again does not repeat it: it may be from before a deploy.
 */
export function forgetShownCopy(): void {
    // A crash in the first render comes before any `navigate`.
    const isCopy =
        staleProps.has(BASE_PROPS) || (isFirstNavigate && isAwaitingServer);

    if (currentPage === null || !isCopy) {
        return;
    }

    const entry = pageCache.entryFor(currentPage, currentPage.url);

    if (entry !== undefined) {
        void pageCache.remove(entry.key);
    }
}

/**
 * Opens the cache for the page about to mount. Called before the page's code
 * is downloaded, so {@link fillInitialPage} rarely has anything left to wait for.
 */
export function warmOfflinePageCache(page: Page | null): void {
    if (page !== null) {
        activateFor(page);
    }
}

/**
 * Switches the cache to the user of the page. The offline page may have none
 * because their session could not be read, and that is no reason to take them
 * for a guest and wipe their copies.
 */
function activateFor(page: Page): void {
    if (page.component !== OFFLINE_COMPONENT) {
        void pageCache.activate(pageOwner(page).userId);
    }
}

/**
 * Completes the initial page, before React mounts it, with the deferred props
 * of its stored copy: the first paint shows the figures rather than skeletons,
 * and the `navigate` listener below has the server refresh them. Gives up after
 * {@link FIRST_RENDER_WAIT_MS}, leaving the page as the document brought it.
 */
export async function fillInitialPage(page: Page): Promise<void> {
    // The first render reads `cachedJson` before any `navigate`.
    currentPage = page;

    // Opened from the device, whole.
    if (initialFill !== null) {
        return;
    }

    const { userId } = pageOwner(page);

    if (userId === null || !isKeptView(page.component)) {
        return;
    }

    let timer: number | undefined;
    const isReady = await Promise.race([
        pageCache.activate(userId).then(
            () => true,
            () => false,
        ),
        new Promise<boolean>((resolve) => {
            timer = window.setTimeout(
                () => resolve(false),
                FIRST_RENDER_WAIT_MS,
            );
        }),
    ]);

    window.clearTimeout(timer);

    if (!isReady) {
        return;
    }

    try {
        initialFill = fillFromEntry(page);
    } catch (error) {
        // An unreadable copy must not keep the app from starting.
        console.debug('Could not use the stored page', error);
    }
}

function fillFromEntry(page: Page): typeof initialFill {
    const entry = usableEntry(page);
    const swCachedAt = readServiceWorkerCachedAt();

    if (entry === undefined) {
        return null;
    }

    if (!describesSameData(entry, page, swCachedAt)) {
        return null;
    }

    if (swCachedAt !== null) {
        page.props = completeCachedHtmlProps(
            entry,
            page.props,
            swCachedAt,
        ) as Page['props'];

        return { cachedAt: entry.cached_at, props: [BASE_PROPS] };
    }

    const props = structuredClone(
        withoutDismissibleNotices(entry.props),
    ) as Page['props'];
    const filled = fillDeferredPropsFromShownPage(page, { ...entry, props });

    return filled.length > 0
        ? { cachedAt: entry.cached_at, props: filled }
        : null;
}

/**
 * The HTML came from the service worker's cache, so the page on screen is as
 * old as that copy. Fill it from the page this cache keeps for the URL (whole
 * when that copy is newer, only what the HTML lacks, like the deferred props,
 * when it is older), then ask the server.
 */
async function revalidateServiceWorkerPage(
    page: Page,
    swCachedAt: number,
): Promise<void> {
    await pageCache.activate(pageOwner(page).userId);

    const entry = usableEntry(page);
    const stillOnPage =
        currentPage !== null &&
        currentPage.component === page.component &&
        pathname(currentPage.url) === pathname(page.url);

    if (entry && stillOnPage && describesSameData(entry, page, swCachedAt)) {
        router.replace({
            props: (current) =>
                completeCachedHtmlProps(entry, current, swCachedAt),
            preserveScroll: true,
            preserveState: true,
        });
        // Either way the oldest data on screen is now the entry's.
        markShownFromCache(page, entry.cached_at);
    }

    revalidate();
}

/**
 * Whether the page on screen is a copy whose fresh response has not landed:
 * what follows from it, like its next page of rows, would not match.
 */
export function isShowingCopy(): boolean {
    return isCopyOnScreen;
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

    keepStorage();
    trackAxiosSaves();
    trackFetchSaves();
    window.addEventListener('offline', () => setBrowserOnline(false));
    window.addEventListener('online', () => {
        setBrowserOnline(true);

        if (staleProps.size > 0) {
            forgetPageVisits();
            // One for news stays one: the page hears of it, and not of a failure.
            revalidate(refresh?.isNews);
        } else {
            catchUpWith(newsAt);
        }
    });

    router.on('before', (event) => {
        const { visit } = event.detail;

        // Before the response on purpose: a logout that fails offline still
        // forgets the pages, which is the safe side on a shared device.
        if (isLogout(visit)) {
            void clearOfflineData();

            return;
        }

        // Its own response already has the change, so only when it was sent.
        if (isUserWrite(visit.method, visit.url)) {
            markWrite();
        }

        visits.set(visit.id, {
            url: visit.url,
            method: visit.method,
            async: visit.async,
            full: visit.only.length === 0 && visit.except.length === 0,
            deferred:
                (visit as PendingVisit & { deferredProps?: boolean })
                    .deferredProps === true,
            only: visit.only,
            startedAt: Date.now(),
        });

        const entry = cachedPageForVisit(
            visit,
            currentPage,
            pageCache,
            navigator.onLine,
            Math.max(lastWriteAt, Number(readStoredValue(LAST_WRITE_KEY))),
        );

        if (entry === null) {
            return openOfflinePage(visit);
        }

        // Inertia's instant visit: it renders this page, then sends the
        // request and applies the response over it.
        visit.component = entry.component;
        visit.pageProps = (current) => propsToDraw(entry, current);
        cachedRenders.set(visit.id, entry.cached_at);
    });

    router.on('navigate', (event) => {
        const { page, type, visitId } = event.detail;
        const isFirst = isFirstNavigate;
        const renderedFromCache =
            visitId === undefined ? undefined : cachedRenders.get(visitId);
        const restoredCachedAt = cachedOnScreen.get(pathAndQuery(page.url));

        if (!isFirst) {
            requestedUrl = null;
        }

        isFirstNavigate = false;
        dropRefresh();
        currentPage = page;
        loadedUrl = page.url;
        activateFor(page);

        if (renderedFromCache !== undefined) {
            cachedRenders.delete(visitId as string);
            markShownFromCache(page, renderedFromCache);
            adoptOpeningVisit(visitId as string);

            return;
        }

        // Back/forward shows the page kept in history, not the one filled.
        if (isFirst && type === 'initial' && initialFill !== null) {
            markShownFromCache(page, initialFill.cachedAt, initialFill.props);

            if (swCachedAt !== null || isAwaitingServer) {
                revalidate();
            }

            return;
        }

        if (isFirst && isAwaitingServer && initialFill !== null) {
            markShownFromCache(page, initialFill.cachedAt);
            revalidate();

            return;
        }

        // `history` too: back/forward into a document the worker served.
        if (isFirst && swCachedAt !== null) {
            markShownFromCache(page, swCachedAt);
            void revalidateServiceWorkerPage(page, swCachedAt);

            return;
        }

        if (type === 'history' && restoredCachedAt !== undefined) {
            markShownFromCache(page, restoredCachedAt);

            if (navigator.onLine) {
                revalidate();
            }

            return;
        }

        requestedAt =
            type === 'history'
                ? (requestedAtByUrl.get(pathAndQuery(page.url)) ??
                  performance.timeOrigin)
                : Date.now();
        markFresh(page);

        // A row edited in place is still the old one in the page history kept.
        if (type === 'history') {
            catchUpWith(Math.max(newsAt, lastWriteAt));
        }

        // A page restored from history may hold figures filled from the cache:
        // storing it would stamp them as new.
        if (isFirst && type !== 'history') {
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

        const { page } = event.detail;
        const filled = fillDeferredPropsFromShownPage(page, currentPage);

        if (filled.length === 0) {
            return;
        }

        filled.forEach((key) => staleProps.add(key));

        // A prefetched response shares its props with Inertia's prefetch cache,
        // which drops from `deferredProps` whatever already has a value: the
        // filled props would never be requested. So take it out of there.
        router.flush(page.url);
    });

    // Settled here rather than on `finish`: a click served by a prefetched
    // response gets its `success` but no `finish` of its own.
    router.on('success', (event) => {
        const { page, visitId } = event.detail;
        const visit = visitId === undefined ? undefined : visits.get(visitId);

        currentPage = page;
        isAwaitingServer = false;
        setRequestFailed(false);

        if (visit === undefined) {
            return;
        }

        visits.delete(visitId as string);

        // An async response for a page already left: Inertia drops it but
        // still reports success with the page on screen.
        if (visit.async && pathname(visit.url) !== pathname(page.url)) {
            return;
        }

        // It landed, or the user has filtered the copy meanwhile.
        if (!visit.async && visit.method === 'get') {
            requestedUrl = null;
        }

        const landed =
            visit.full &&
            !visit.async &&
            visit.method === 'get' &&
            refresh?.cancel
                ? refresh
                : null;

        if (landed !== null) {
            landed.cancel = null;

            // The user saved something while this was on its way: what they see
            // has it and the response may not.
            if (mayMissSave(visit.startedAt)) {
                landed.openingVisitId = undefined;
                landed.missedSave = true;
                // Later: this visit has not finished.
                window.setTimeout(advanceRefresh);

                return;
            }

            dropRefresh();
        }

        if (visit.full) {
            if (isCopyOnScreen) {
                isCopyOnScreen = false;
                announceCopyReplaced(page.props);
            }

            staleProps.delete(BASE_PROPS);
            loadedUrl = page.url;
            requestedAt = visit.startedAt;
        }

        const wasStale = staleProps.size > 0;

        // Not only Inertia's deferred request: the retry of one that died
        // (deferred-props-recovery) is a plain partial reload.
        visit.only.forEach((key) => staleProps.delete(key));

        // A partial reload refreshes a few props, not the page: storing it
        // would stamp the rest as new, unless those were the last stale ones.
        if (
            (!visit.full && !visit.deferred && !wasStale) ||
            staleProps.size > 0
        ) {
            return;
        }

        markFresh(page);
        store(page);
        catchUpWith(newsAt);
    });

    // A response, even an error one, means the server is reachable.
    router.on('error', () => setRequestFailed(false));
    router.on('httpException', (event) => {
        // Opened from the device, the page waits for the server to be back.
        setRequestFailed(
            isAwaitingServer && isServerDown(event.detail.response.status),
        );

        // Inertia's error dialog, over a page the user did not ask to refresh.
        if ((refresh?.isNews || isAwaitingServer) && refresh?.cancel != null) {
            return false;
        }
    });

    router.on('networkError', (event) => {
        const failedUrl = (event.detail.error as { url?: string }).url;

        // The same requests failed-navigation-toast ignores: our own page
        // departure, a prefetch or a poll.
        if (
            isLeavingPage() ||
            (failedUrl !== undefined && wasUnattended(failedUrl))
        ) {
            return;
        }

        setRequestFailed(true);
    });

    router.on('finish', (event) => {
        const { id, cancelled, interrupted } = event.detail.visit;

        visits.delete(id);

        if (refresh?.openingVisitId === id) {
            refresh.cancel = null;

            // Failed: asking again at once would only fail again.
            if (!cancelled && !interrupted) {
                dropRefresh();
            }
        }

        advanceRefresh();
    });

    // After a deploy, a page visit gets a 409 and Inertia loads the URL in
    // full. The service worker would answer that navigation with its cached
    // HTML of the old version (old assets, same 409 next time), so drop its
    // pages first and navigate once they are gone. Async visits (polls) are
    // left alone: Inertia does not reload for those.
    router.on('location', (event) => {
        const { url, versionChange } = event.detail;

        if (!versionChange || !isPageVisitInFlight()) {
            return;
        }

        event.preventDefault();

        // A second 409 (a deferred group answered alongside) must not start
        // another load that aborts this one.
        if (reloadingForDeploy) {
            return;
        }

        reloadingForDeploy = true;

        void deleteServiceWorkerCaches(SW_PAGES_CACHE_PREFIX).then(() => {
            const here = new URL(window.location.href);

            if (
                here.origin + here.pathname + here.search ===
                url.origin + url.pathname + url.search
            ) {
                window.location.reload();
            } else {
                window.location.href = url.href;
            }
        });
    });
}
