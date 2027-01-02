import type { Page, PageProps, PendingVisit } from '@inertiajs/core';
import { pathAndQuery } from './offline-status';

/**
 * The main views kept for offline use, by Inertia component. Only these are
 * stored, so only these can ever be rendered from the cache.
 *
 * The copy is drawn first and the fresh response lands on the mounted page, so
 * a view here draws from its props, or from JSON kept with
 * {@link JSON_COMPONENT}; one that copies a prop into state at mount takes the
 * fresh one through `useCopyReplaced()`. If everything it draws is stored, add
 * its path to FILLED_VIEW_PATHS in public/sw.js.
 */
const CACHED_COMPONENTS = new Set([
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

/** Each opened from the list it is in, not on its own. */
const DETAIL_COMPONENTS = new Set([
    'Accounts/Show',
    'budgets/show',
    'savings-goals/show',
]);

/**
 * Views that list what the user edits. Online, a copy from before their last
 * save is not drawn: for a moment the save would look undone. The others only
 * add it up, and say that they are updating.
 */
const EDITED_COMPONENTS = new Set([
    'forecast/index',
    'transactions/index',
    'Accounts/Show',
    'budgets/index',
    'budgets/show',
    'savings-goals/show',
]);

/** The view that pages and filters its rows on the server, by its URL. */
const TRANSACTIONS_COMPONENT = 'transactions/index';

/**
 * The `component` of the entries that are no page but the JSON a page asked for
 * after mounting, under the URL it came from.
 */
export const JSON_COMPONENT = 'json';

/**
 * The page of the app shell (public/sw.js): what opens where the device has no
 * copy of what was asked for.
 */
export const OFFLINE_COMPONENT = 'offline';

/**
 * The entry with the {@link SESSION_PROPS} of whoever is signed in, for a start
 * without the server. Its key has no user in front, so there is only ever one,
 * and it is not loaded with the pages.
 */
export const SESSION_KEY = 'session';

const DISMISSIBLE_PROPS = new Set([
    'setupChecklist',
    'monthlySummary',
    'aiConnectorNotice',
]);

/**
 * How many pages one user keeps. The newest page of each main view always
 * stays, so a run of filtered URLs cannot push the dashboard out.
 */
export const PAGE_CACHE_LIMIT = 30;

/**
 * How many JSON answers one user keeps, apart from the pages so neither pushes
 * the other out. One month of cashflow is six.
 */
export const JSON_CACHE_LIMIT = 100;

/**
 * Shared props about the session rather than the page's data: never stored,
 * always taken from the live page when an entry renders, so a cached page
 * cannot bring back another language, plan or feature set. Not every shared
 * prop: some share a name with a page prop (Accounts/Index has its own
 * `accounts`), and those belong to the page.
 */
export const SESSION_PROPS = [
    'auth',
    'errors',
    'flash',
    'features',
    'locale',
    'translations',
    'currencies',
    'formatLocales',
];

/**
 * An Inertia page as it was last seen complete: deferred props included, so an
 * offline dashboard renders its data rather than its skeletons. Without the
 * {@link SESSION_PROPS}.
 */
export interface CachedPage {
    /** `user:space:path?query`, see {@link pageCacheKey}. */
    key: string;
    user_id: string;
    component: string;
    props: PageProps;
    url: string;
    version: string | null;
    cached_at: number;
    /** The user's main currency then, which its figures don't say themselves. */
    currency?: string;
}

interface PageOwner {
    userId: string | null;
    spaceId: string | null;
}

export function pageOwner(page: Page): PageOwner {
    const user = (
        page.props as {
            auth?: {
                user?: { id?: string; current_space_id?: string | null };
            };
        }
    ).auth?.user;

    return {
        userId: user?.id ?? null,
        spaceId: user?.current_space_id ?? null,
    };
}

export function pageCacheKey(
    owner: PageOwner & { userId: string },
    url: string | URL,
): string {
    return `${owner.userId}:${owner.spaceId ?? '-'}:${pathAndQuery(url)}`;
}

function pathname(url: string): string {
    return new URL(url, window.location.origin).pathname;
}

function getPath(source: unknown, path: string): unknown {
    return path
        .split('.')
        .reduce<unknown>(
            (value, segment) =>
                value !== null && typeof value === 'object'
                    ? (value as Record<string, unknown>)[segment]
                    : undefined,
            source,
        );
}

function setPath(
    target: Record<string, unknown>,
    path: string,
    value: unknown,
): void {
    const segments = path.split('.');
    const last = segments.pop() as string;
    let node = target;

    for (const segment of segments) {
        const child = node[segment];
        node[segment] =
            child !== null && typeof child === 'object' ? { ...child } : {};
        node = node[segment] as Record<string, unknown>;
    }

    node[last] = value;
}

function deferredKeys(groups: Page['deferredProps'] | undefined): string[] {
    return Object.values(groups ?? {}).flat();
}

function hasFlash(page: Page): boolean {
    const sharedFlash = (page.props as { flash?: Record<string, unknown> })
        .flash;

    return (
        Object.keys(page.flash ?? {}).length > 0 ||
        Object.values(sharedFlash ?? {}).some(
            (value) => value !== null && value !== undefined,
        )
    );
}

/**
 * Whether a page is worth storing: a main view whose deferred props have all
 * arrived, with no validation errors or flash messages that would replay later.
 */
export function shouldStorePage(page: Page): boolean {
    if (!CACHED_COMPONENTS.has(page.component)) {
        return false;
    }

    if (Object.keys(page.props.errors ?? {}).length > 0 || hasFlash(page)) {
        return false;
    }

    // A new budget still looking for its transactions, which the page waits for.
    if (getPath(page.props, 'currentPeriod.processing_historical') === true) {
        return false;
    }

    const rescued = new Set(page.rescuedProps ?? []);

    return deferredKeys(page.initialDeferredProps ?? page.deferredProps).every(
        (key) => !rescued.has(key) && getPath(page.props, key) !== undefined,
    );
}

/**
 * A plain GET navigation to another page: the only visits a cached page may
 * stand in for. Partial reloads, preserveState visits, async requests, polls,
 * prefetches and instant visits keep their usual behaviour.
 */
export function isPlainPageVisit(visit: PendingVisit): boolean {
    const internal = visit as PendingVisit & {
        deferredProps?: boolean;
        poll?: boolean;
    };

    return (
        visit.method === 'get' &&
        !visit.async &&
        !visit.prefetch &&
        visit.preserveState === false &&
        visit.only.length === 0 &&
        visit.except.length === 0 &&
        !visit.component &&
        !visit.pageProps &&
        internal.deferredProps !== true &&
        internal.poll !== true
    );
}

/**
 * The cached page a navigation should render while its request is in flight,
 * if any: same user and space as the page on screen, a different URL, and the
 * same asset version. An entry from another deploy only serves while there is
 * no other to be had: its props may not be what this code expects. A change in
 * what stored figures mean has to empty the table (dexie-db.ts, version 11).
 *
 * `lastWriteAt` is when the user last saved something in this tab, epoch ms.
 */
export function cachedPageForVisit(
    visit: PendingVisit,
    currentPage: Page | null,
    cache: PageCache,
    browserOnline: boolean,
    lastWriteAt = 0,
): CachedPage | null {
    if (currentPage === null || !isPlainPageVisit(visit)) {
        return null;
    }

    if (pathAndQuery(visit.url) === pathAndQuery(currentPage.url)) {
        return null;
    }

    const entry = cache.entryFor(currentPage, visit.url);

    if (entry === undefined) {
        return null;
    }

    if (browserOnline && entry.version !== currentPage.version) {
        return null;
    }

    if (
        browserOnline &&
        EDITED_COMPONENTS.has(entry.component) &&
        entry.cached_at < lastWriteAt
    ) {
        return null;
    }

    return entry;
}

/**
 * The entry to keep for a page, under the URL it was loaded from: a page can
 * rewrite its own URL on mount (cashflow adds its default period), and the
 * links people click still ask for the original one.
 */
export function storedPage(
    page: Page,
    userId: string,
    loadedUrl: string,
    cachedAt: number,
): CachedPage {
    const session = new Set(SESSION_PROPS);

    return {
        key: pageCacheKey({ ...pageOwner(page), userId }, loadedUrl),
        user_id: userId,
        component: page.component,
        props: {
            ...Object.fromEntries(
                Object.entries(page.props).filter(([key]) => !session.has(key)),
            ),
            // Whoever sees the copy has seen its rows: none is new any more.
            ...('lastVisitAt' in page.props ? { lastVisitAt: null } : {}),
        },
        url: loadedUrl,
        version: page.version,
        cached_at: cachedAt,
        currency: currencyOf(page),
    };
}

/** What the amounts of a page are in: they do not say so themselves. */
export function currencyOf(page: Page): string | undefined {
    return (page.props as { auth?: { user?: { currency_code?: string } } }).auth
        ?.user?.currency_code;
}

/**
 * The props to draw an entry with in the session of the live page, but for the
 * currency: changing it does not convert the figures already stored.
 */
export function propsToDraw(entry: CachedPage, live: PageProps): PageProps {
    const props = withLiveSessionProps(entry.props, live);
    const auth = props.auth as { user?: object | null } | undefined;

    return entry.currency === undefined || !auth?.user
        ? props
        : ({
              ...props,
              auth: {
                  ...auth,
                  user: { ...auth.user, currency_code: entry.currency },
              },
          } as PageProps);
}

/** The session of the page on screen, without what it says only once. */
export function sessionEntry(
    page: Page,
    userId: string,
    cachedAt: number,
): CachedPage {
    return {
        key: SESSION_KEY,
        user_id: userId,
        component: SESSION_KEY,
        props: Object.fromEntries(
            SESSION_PROPS.filter(
                (key) =>
                    key in page.props && key !== 'errors' && key !== 'flash',
            ).map((key) => [key, page.props[key]]),
        ) as PageProps,
        url: '',
        version: page.version,
        cached_at: cachedAt,
    };
}

/** A view the device can open, as its offline page lists it. */
export interface KeptView {
    component: string;
    url: string;
}

/** Whether copies of this view are kept, see {@link CACHED_COMPONENTS}. */
export function isKeptView(component: string): boolean {
    return CACHED_COMPONENTS.has(component);
}

/**
 * Whether the copy's deferred props still describe a page that came with newer
 * props of its own. An account the copy has never heard of would read as a
 * balance of 0, and a new widget as an empty dashboard: skeletons are better.
 * So would the totals of a filter next to rows they don't add up.
 * Always so when the page is cached HTML older than the copy, which then
 * replaces all of it.
 */
export function describesSameData(
    entry: CachedPage,
    page: Page,
    htmlCachedAt: number | null,
): boolean {
    if (htmlCachedAt !== null && entry.cached_at >= htmlCachedAt) {
        return true;
    }

    const outline = (props: PageProps) =>
        JSON.stringify([
            props.selectedDashboard ?? null,
            props.firstDashboardState ?? null,
            Array.isArray(props.accounts)
                ? props.accounts.map(({ id }: { id: string }) => id).sort()
                : null,
            page.component === TRANSACTIONS_COMPONENT
                ? props.transactions
                : null,
        ]);

    return outline(entry.props) === outline(page.props);
}

/**
 * The entry's props without the notices a user can dismiss: dismissing one does
 * not touch the copy, so it would come back for a moment on the next load.
 */
export function withoutDismissibleNotices(props: PageProps): PageProps {
    return Object.fromEntries(
        Object.entries(props).filter(([key]) => !DISMISSIBLE_PROPS.has(key)),
    );
}

/**
 * The props of a page the service worker answered with its cached HTML,
 * completed from the stored copy: all of it when that copy is newer than the
 * HTML, otherwise only what the HTML lacks (the deferred props).
 */
export function completeCachedHtmlProps(
    entry: CachedPage,
    props: PageProps,
    htmlCachedAt: number,
): PageProps {
    return entry.cached_at >= htmlCachedAt
        ? { ...props, ...withLiveSessionProps(entry.props, props) }
        : { ...structuredClone(entry.props), ...props };
}

/** The cached props with the live page's session props on top. */
export function withLiveSessionProps(
    cached: PageProps,
    live: PageProps,
): PageProps {
    return {
        ...structuredClone(cached),
        ...Object.fromEntries(
            SESSION_PROPS.filter((key) => key in live).map((key) => [
                key,
                live[key],
            ]),
        ),
    };
}

/**
 * Copies onto a fresh response the deferred props it is still missing, from the
 * cached page on screen, so revalidating does not flash the skeletons back
 * while the fresh deferred props load. Returns the keys it filled: they stay
 * stale until their own request lands.
 */
export function fillDeferredPropsFromShownPage(
    response: Page,
    shown: Pick<Page, 'component' | 'url' | 'props'>,
): string[] {
    // By path, as cashflow rewrites its query once open. The totals of the
    // transactions are those of their filters.
    const view =
        response.component === TRANSACTIONS_COMPONENT ? pathAndQuery : pathname;

    if (
        response.component !== shown.component ||
        view(response.url) !== view(shown.url)
    ) {
        return [];
    }

    const filled = deferredKeys(response.deferredProps).filter(
        (key) =>
            getPath(response.props, key) === undefined &&
            getPath(shown.props, key) !== undefined,
    );

    filled.forEach((key) =>
        setPath(response.props, key, getPath(shown.props, key)),
    );

    return filled;
}

/** Where cached pages live between sessions. */
export interface PageCacheBackend {
    loadForUser(userId: string): Promise<CachedPage[]>;
    put(entry: CachedPage): Promise<void>;
    remove(keys: string[]): Promise<void>;
    /** Whether anything is stored for someone other than `userId` (anyone, for null). */
    hasEntriesNotOwnedBy(userId: string | null): Promise<boolean>;
    clear(): Promise<void>;
}

/** The keys over the limit: oldest first, never the newest of a component. */
function keysToEvict(entries: CachedPage[], limit: number): string[] {
    const newestFirst = [...entries].sort((a, b) => b.cached_at - a.cached_at);
    const components = new Set<string>();
    const kept = new Set<string>();

    newestFirst.forEach((entry) => {
        if (!components.has(entry.component)) {
            components.add(entry.component);
            kept.add(entry.key);
        }
    });

    newestFirst.forEach((entry) => {
        if (kept.size < limit) {
            kept.add(entry.key);
        }
    });

    return newestFirst
        .filter((entry) => !kept.has(entry.key))
        .map((entry) => entry.key);
}

/**
 * The pages of the signed-in user, mirrored in memory so a navigation can
 * decide synchronously (Inertia's `before` event) whether to render one.
 */
export class PageCache {
    /** Undefined until the first activation, so a guest's first one still checks. */
    private userId: string | null | undefined = undefined;

    private entries = new Map<string, CachedPage>();

    private activation: Promise<void> = Promise.resolve();

    constructor(
        private readonly backend: PageCacheBackend,
        private readonly onForeignEntries: () => Promise<void>,
    ) {}

    get owner(): string | null {
        return this.userId ?? null;
    }

    /**
     * Switches the cache to the user now signed in (null for a guest). Pages of
     * anyone else are wiped first, so they can never render.
     */
    activate(userId: string | null): Promise<void> {
        if (userId === this.userId) {
            return this.activation;
        }

        this.userId = userId;
        this.entries = new Map();

        this.activation = (async () => {
            if (await this.backend.hasEntriesNotOwnedBy(userId)) {
                await this.onForeignEntries();
            }

            if (userId === null) {
                return;
            }

            const loaded = await this.backend.loadForUser(userId);

            if (this.userId === userId) {
                // A page stored while this was loading is newer than its copy.
                loaded
                    .filter((entry) => !this.entries.has(entry.key))
                    .forEach((entry) => this.entries.set(entry.key, entry));
            }
        })();

        return this.activation;
    }

    /**
     * The entry for `url` as seen from `page`: same user and space. Never one
     * of another user, whatever is on disk.
     */
    entryFor(page: Page, url: string | URL): CachedPage | undefined {
        const owner = pageOwner(page);

        if (owner.userId === null || owner.userId !== this.owner) {
            return undefined;
        }

        return this.entries.get(
            pageCacheKey({ ...owner, userId: owner.userId }, url),
        );
    }

    /**
     * The copy that best answers `url` when the server cannot: its own, or else
     * the view's as it opens from the menu, or else the newest of that path. A
     * page knows its own URL, so nothing passes for what it is not.
     */
    bestEntryFor(page: Page, url: string): CachedPage | undefined {
        const path = pathname(url);

        return (
            this.entryFor(page, url) ??
            this.entryFor(page, path) ??
            this.pagesOf(page).find((entry) => pathname(entry.url) === path)
        );
    }

    /** The newest JSON answer of the path of `url`, whatever its query. */
    newestAnswer(page: Page, url: string): CachedPage | undefined {
        return [...this.entries.values()]
            .filter(
                (entry) =>
                    entry.component === JSON_COMPONENT &&
                    pathname(entry.url) === pathname(url) &&
                    this.entryFor(page, entry.url) === entry,
            )
            .sort((a, b) => b.cached_at - a.cached_at)[0];
    }

    /** One URL for each main view with a copy, the plain one if there is. */
    keptViews(page: Page): KeptView[] {
        const pages = this.pagesOf(page);

        return [...CACHED_COMPONENTS].flatMap((component) => {
            const copies = pages.filter(
                (entry) => entry.component === component,
            );
            const copy =
                copies.find(({ url }) => !url.includes('?')) ?? copies[0];

            return copy === undefined || DETAIL_COMPONENTS.has(component)
                ? []
                : [{ component, url: copy.url }];
        });
    }

    /** The stored pages of the user and space of `page`, newest first. */
    private pagesOf(page: Page): CachedPage[] {
        return [...this.entries.values()]
            .filter(
                (entry) =>
                    entry.component !== JSON_COMPONENT &&
                    this.entryFor(page, entry.url) === entry,
            )
            .sort((a, b) => b.cached_at - a.cached_at);
    }

    async put(entry: CachedPage): Promise<void> {
        if (entry.user_id !== this.userId) {
            return;
        }

        this.entries.set(entry.key, entry);

        const isJson = entry.component === JSON_COMPONENT;
        const evicted = keysToEvict(
            [...this.entries.values()].filter(
                ({ component }) => (component === JSON_COMPONENT) === isJson,
            ),
            isJson ? JSON_CACHE_LIMIT : PAGE_CACHE_LIMIT,
        );

        evicted.forEach((key) => this.entries.delete(key));

        await this.backend.put(entry);

        if (evicted.length > 0) {
            await this.backend.remove(evicted);
        }
    }

    async remove(key: string): Promise<void> {
        if (!this.entries.has(key)) {
            return;
        }

        this.entries.delete(key);
        await this.backend.remove([key]);
    }

    async clear(): Promise<void> {
        this.entries = new Map();
        await this.backend.clear();
    }
}
