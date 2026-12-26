import type { Page, PendingVisit } from '@inertiajs/core';
import { pathAndQuery } from './offline-status';

/**
 * The main views kept for offline use, by Inertia component. Only these are
 * stored, so only these can ever be rendered from the cache.
 */
const CACHED_COMPONENTS = new Set([
    'dashboard',
    'cashflow/index',
    'forecast/index',
    'transactions/index',
    'Accounts/Index',
    'Accounts/Show',
]);

/** How many pages one user keeps; the oldest go first. */
export const PAGE_CACHE_LIMIT = 30;

/**
 * An Inertia page as it was last seen complete: deferred props included, so an
 * offline dashboard renders its data rather than its skeletons.
 */
export interface CachedPage {
    /** `user:space:path?query`, see {@link pageCacheKey}. */
    key: string;
    user_id: string;
    component: string;
    props: Page['props'];
    url: string;
    version: string | null;
    cached_at: number;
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
 * same asset version (an entry from another deploy is dropped instead).
 */
export function cachedPageForVisit(
    visit: PendingVisit,
    currentPage: Page | null,
    cache: PageCache,
): CachedPage | null {
    if (currentPage === null || !isPlainPageVisit(visit)) {
        return null;
    }

    const owner = pageOwner(currentPage);

    if (owner.userId === null || owner.userId !== cache.owner) {
        return null;
    }

    if (pathAndQuery(visit.url) === pathAndQuery(currentPage.url)) {
        return null;
    }

    const entry = cache.get(
        pageCacheKey({ ...owner, userId: owner.userId }, visit.url),
    );

    if (entry === undefined) {
        return null;
    }

    if (entry.version !== currentPage.version) {
        void cache.remove(entry.key);

        return null;
    }

    return entry;
}

export function storedPage(
    page: Page,
    userId: string,
    cachedAt: number,
): CachedPage {
    return {
        key: pageCacheKey({ ...pageOwner(page), userId }, page.url),
        user_id: userId,
        component: page.component,
        props: page.props,
        url: page.url,
        version: page.version,
        cached_at: cachedAt,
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
    shown: Page,
): string[] {
    if (
        response.component !== shown.component ||
        pathAndQuery(response.url) !== pathAndQuery(shown.url)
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

    get(key: string): CachedPage | undefined {
        return this.entries.get(key);
    }

    async put(entry: CachedPage): Promise<void> {
        if (entry.user_id !== this.userId) {
            return;
        }

        this.entries.set(entry.key, entry);

        const evicted = [...this.entries.values()]
            .sort((a, b) => b.cached_at - a.cached_at)
            .slice(PAGE_CACHE_LIMIT)
            .map((stale) => stale.key);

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
