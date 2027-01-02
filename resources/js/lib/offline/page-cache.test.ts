import type { Page, PendingVisit } from '@inertiajs/core';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
    cachedPageForVisit,
    fillDeferredPropsFromShownPage,
    JSON_CACHE_LIMIT,
    JSON_COMPONENT,
    PAGE_CACHE_LIMIT,
    PageCache,
    pageCacheKey,
    shouldStorePage,
    storedPage,
    withLiveSessionProps,
    type CachedPage,
    type PageCacheBackend,
} from './page-cache';

const ALICE = 'user-alice';
const BOB = 'user-bob';

function makePage(overrides: Partial<Page> = {}, props = {}): Page {
    return {
        component: 'dashboard',
        url: '/dashboard',
        version: 'v1',
        flash: {},
        rescuedProps: [],
        props: {
            errors: {},
            flash: { success: null, error: null },
            auth: { user: { id: ALICE, current_space_id: 'space-1' } },
            ...props,
        },
        rememberedState: {},
        ...overrides,
    } as Page;
}

function makeVisit(url: string, overrides: Partial<PendingVisit> = {}) {
    return {
        url: new URL(url, window.location.origin),
        method: 'get',
        async: false,
        prefetch: false,
        preserveState: false,
        only: [],
        except: [],
        component: null,
        pageProps: null,
        ...overrides,
    } as unknown as PendingVisit;
}

class MemoryBackend implements PageCacheBackend {
    rows = new Map<string, CachedPage>();

    async loadForUser(userId: string) {
        return [...this.rows.values()].filter((row) => row.user_id === userId);
    }

    async put(entry: CachedPage) {
        this.rows.set(entry.key, entry);
    }

    async remove(keys: string[]) {
        keys.forEach((key) => this.rows.delete(key));
    }

    async hasEntriesNotOwnedBy(userId: string | null) {
        return [...this.rows.values()].some((row) => row.user_id !== userId);
    }

    async clear() {
        this.rows.clear();
    }
}

function entryFor(page: Page, cachedAt = 1_000): CachedPage {
    return storedPage(page, ALICE, page.url, cachedAt);
}

describe('pageCacheKey', () => {
    it('keys by user, space and path with query, ignoring the hash', () => {
        expect(
            pageCacheKey(
                { userId: ALICE, spaceId: 'space-1' },
                '/transactions?page=2#top',
            ),
        ).toBe(`${ALICE}:space-1:/transactions?page=2`);
        expect(
            pageCacheKey({ userId: ALICE, spaceId: null }, '/cashflow'),
        ).toBe(`${ALICE}:-:/cashflow`);
    });

    it('gives each space its own entry for the same URL', () => {
        expect(
            pageCacheKey({ userId: ALICE, spaceId: 'a' }, '/dashboard'),
        ).not.toBe(pageCacheKey({ userId: ALICE, spaceId: 'b' }, '/dashboard'));
    });
});

describe('shouldStorePage', () => {
    const deferredProps = { charts: ['netWorth', 'spending'] };

    it('stores a main view once every deferred prop has arrived', () => {
        expect(
            shouldStorePage(
                makePage(
                    { initialDeferredProps: deferredProps },
                    {
                        netWorth: [],
                        spending: 0,
                    },
                ),
            ),
        ).toBe(true);
    });

    it('waits while a deferred prop is still missing', () => {
        expect(
            shouldStorePage(makePage({ deferredProps }, { netWorth: [] })),
        ).toBe(false);
    });

    it('waits for a new budget to find its transactions', () => {
        const budget = (processing_historical: boolean) =>
            makePage(
                { component: 'budgets/show', url: '/budgets/1' },
                { currentPeriod: { processing_historical } },
            );

        expect(shouldStorePage(budget(true))).toBe(false);
        expect(shouldStorePage(budget(false))).toBe(true);
    });

    it('skips rescued deferred props, errors, flash and other pages', () => {
        const complete = { netWorth: [], spending: 0 };

        expect(
            shouldStorePage(
                makePage(
                    { deferredProps, rescuedProps: ['spending'] },
                    complete,
                ),
            ),
        ).toBe(false);
        expect(
            shouldStorePage(makePage({}, { errors: { name: 'Required' } })),
        ).toBe(false);
        expect(
            shouldStorePage(
                makePage({}, { flash: { success: 'Saved', error: null } }),
            ),
        ).toBe(false);
        expect(shouldStorePage(makePage({ flash: { toast: 'Hi' } }))).toBe(
            false,
        );
        expect(
            shouldStorePage(makePage({ component: 'settings/profile' })),
        ).toBe(false);
    });
});

describe('fillDeferredPropsFromShownPage', () => {
    it('fills only the deferred props the fresh response lacks', () => {
        const shown = makePage(
            {},
            { netWorth: [1], spending: 5, accounts: 'old' },
        );
        const response = makePage(
            { deferredProps: { charts: ['netWorth', 'spending'] } },
            { accounts: 'fresh', spending: 9 },
        );

        expect(fillDeferredPropsFromShownPage(response, shown)).toEqual([
            'netWorth',
        ]);
        expect(response.props).toMatchObject({
            accounts: 'fresh',
            netWorth: [1],
            spending: 9,
        });
    });

    it('still fills when the page rewrote its query on mount', () => {
        const response = makePage({
            url: '/dashboard',
            deferredProps: { charts: ['netWorth'] },
        });

        expect(
            fillDeferredPropsFromShownPage(
                response,
                makePage({ url: '/dashboard?period=month' }, { netWorth: [1] }),
            ),
        ).toEqual(['netWorth']);
    });

    it('never gives a filter of the transactions the totals of another', () => {
        const filtered = (search: string, overrides = {}, props = {}) =>
            makePage(
                {
                    component: 'transactions/index',
                    url: `/transactions?search=${search}`,
                    ...overrides,
                },
                props,
            );
        const fill = (search: string) =>
            fillDeferredPropsFromShownPage(
                filtered(search, {
                    deferredProps: { default: ['filterSummary'] },
                }),
                filtered('rent', {}, { filterSummary: { count: 1 } }),
            );

        expect(fill('rent')).toEqual(['filterSummary']);
        expect(fill('food')).toEqual([]);
    });

    it('leaves a response for another page alone', () => {
        const response = makePage({
            url: '/cashflow',
            deferredProps: { charts: ['netWorth'] },
        });

        expect(
            fillDeferredPropsFromShownPage(
                response,
                makePage({}, { netWorth: [1] }),
            ),
        ).toEqual([]);
        expect(response.props).not.toHaveProperty('netWorth');
    });
});

describe('PageCache', () => {
    let backend: MemoryBackend;
    let onForeignEntries: ReturnType<typeof vi.fn<() => Promise<void>>>;
    let cache: PageCache;

    beforeEach(() => {
        backend = new MemoryBackend();
        onForeignEntries = vi.fn(() => backend.clear());
        cache = new PageCache(backend, onForeignEntries);
    });

    it('loads the signed-in user pages into memory', async () => {
        const entry = entryFor(makePage());
        await backend.put(entry);

        await cache.activate(ALICE);

        expect(cache.entryFor(makePage(), '/dashboard')).toEqual(entry);
        expect(onForeignEntries).not.toHaveBeenCalled();
    });

    it('wipes everything when pages of another user are found', async () => {
        await backend.put(entryFor(makePage()));

        await cache.activate(BOB);

        expect(onForeignEntries).toHaveBeenCalledOnce();
        expect(backend.rows.size).toBe(0);
        expect(cache.entryFor(makePage(), '/dashboard')).toBeUndefined();
    });

    it('wipes everything for a guest when anything is stored', async () => {
        await backend.put(entryFor(makePage()));

        await cache.activate(null);

        expect(onForeignEntries).toHaveBeenCalledOnce();
    });

    it('refuses pages of anyone but the active user', async () => {
        await cache.activate(BOB);
        await cache.put(entryFor(makePage()));

        expect(backend.rows.size).toBe(0);
    });

    it('keeps only the latest pages of the user', async () => {
        await cache.activate(ALICE);

        for (let index = 0; index <= PAGE_CACHE_LIMIT; index++) {
            await cache.put(
                entryFor(makePage({ url: `/accounts/${index}` }), index),
            );
        }

        expect(backend.rows.size).toBe(PAGE_CACHE_LIMIT);
        expect(cache.entryFor(makePage(), '/accounts/0')).toBeUndefined();
    });

    it('caps the JSON answers apart from the pages', async () => {
        await cache.activate(ALICE);
        await cache.put(entryFor(makePage(), 0));

        for (let index = 0; index <= JSON_CACHE_LIMIT; index++) {
            await cache.put(
                entryFor(
                    makePage({
                        component: JSON_COMPONENT,
                        url: `/api/${index}`,
                    }),
                    index,
                ),
            );
        }

        expect(cache.entryFor(makePage(), '/dashboard')).toBeDefined();
        expect(cache.entryFor(makePage(), '/api/0')).toBeUndefined();
        expect(backend.rows.size).toBe(JSON_CACHE_LIMIT + 1);
    });

    it('never evicts the newest page of a main view', async () => {
        await cache.activate(ALICE);
        await cache.put(
            entryFor(
                makePage({ component: 'Accounts/Index', url: '/accounts' }),
                0,
            ),
        );

        for (let index = 1; index <= PAGE_CACHE_LIMIT; index++) {
            await cache.put(
                entryFor(makePage({ url: `/transactions?q=${index}` }), index),
            );
        }

        expect(cache.entryFor(makePage(), '/accounts')).toBeDefined();
        expect(cache.entryFor(makePage(), '/transactions?q=1')).toBeUndefined();
    });
});

describe('storedPage', () => {
    it('leaves the session props out and keys by the URL it was loaded from', () => {
        const page = makePage(
            { url: '/cashflow?period=2026-12', component: 'cashflow/index' },
            { summary: 1, translations: { Hi: 'Hola' }, accounts: ['own'] },
        );

        const entry = storedPage(page, ALICE, '/cashflow', 5);

        expect(entry.key).toBe(`${ALICE}:space-1:/cashflow`);
        expect(entry.url).toBe('/cashflow');
        // `accounts` is shared too, but here it is the page's own prop.
        expect(entry.props).toEqual({ summary: 1, accounts: ['own'] });
    });

    it('forgets when the last visit was: the rows of a copy are all seen', () => {
        const page = makePage({}, { lastVisitAt: '2026-12-01T00:00:00Z' });

        expect(entryFor(page).props).toEqual({ lastVisitAt: null });
    });

    it('renders an entry with the live session props on top', () => {
        expect(
            withLiveSessionProps(
                { summary: 1, accounts: ['cached'] },
                { auth: { user: 'live' }, accounts: ['live shared'] },
            ),
        ).toEqual({ summary: 1, accounts: ['cached'], auth: { user: 'live' } });
    });
});

describe('cachedPageForVisit', () => {
    let backend: MemoryBackend;
    let cache: PageCache;
    const current = makePage({ component: 'cashflow/index', url: '/cashflow' });

    beforeEach(async () => {
        backend = new MemoryBackend();
        cache = new PageCache(backend, () => backend.clear());
        await cache.activate(ALICE);
        await cache.put(entryFor(makePage()));
    });

    it('renders the cached page for a plain visit to it', () => {
        expect(
            cachedPageForVisit(makeVisit('/dashboard'), current, cache, true),
        ).toMatchObject({ component: 'dashboard', url: '/dashboard' });
    });

    it.each([
        ['preserveState', { preserveState: true }],
        ['partial reload', { only: ['netWorth'] }],
        ['except', { except: ['netWorth'] }],
        ['async', { async: true }],
        ['prefetch', { prefetch: true }],
        ['post', { method: 'post' }],
        ['instant visit', { component: 'dashboard' }],
        ['deferred props', { deferredProps: true }],
    ])('leaves a %s visit alone', (_label, overrides) => {
        expect(
            cachedPageForVisit(
                makeVisit('/dashboard', overrides as Partial<PendingVisit>),
                current,
                cache,
                true,
            ),
        ).toBeNull();
    });

    it('does not stand in for the page already on screen', () => {
        expect(
            cachedPageForVisit(
                makeVisit('/dashboard'),
                makePage({ component: 'dashboard', url: '/dashboard' }),
                cache,
                true,
            ),
        ).toBeNull();
    });

    it('misses for another query string or space', () => {
        expect(
            cachedPageForVisit(
                makeVisit('/dashboard?period=year'),
                current,
                cache,
                true,
            ),
        ).toBeNull();
        expect(
            cachedPageForVisit(
                makeVisit('/dashboard'),
                makePage(
                    { url: '/cashflow' },
                    {
                        auth: {
                            user: { id: ALICE, current_space_id: 'space-2' },
                        },
                    },
                ),
                cache,
                true,
            ),
        ).toBeNull();
    });

    it('renders a page cached under another asset version only while offline', () => {
        const deployed = makePage({ url: '/cashflow', version: 'v2' });
        const render = (browserOnline: boolean) =>
            cachedPageForVisit(
                makeVisit('/dashboard'),
                deployed,
                cache,
                browserOnline,
            );

        expect(render(true)).toBeNull();
        expect(render(false)?.url).toBe('/dashboard');
    });

    it('renders rows from before the last save only while offline', async () => {
        const cachedAt = 1_000;
        await cache.put(
            entryFor(
                makePage({
                    component: 'transactions/index',
                    url: '/transactions',
                }),
                cachedAt,
            ),
        );
        const render = (
            url: string,
            browserOnline: boolean,
            lastWriteAt: number,
        ) =>
            cachedPageForVisit(
                makeVisit(url),
                current,
                cache,
                browserOnline,
                lastWriteAt,
            );

        expect(render('/transactions', true, cachedAt - 1)).not.toBeNull();
        expect(render('/transactions', true, cachedAt + 1)).toBeNull();
        expect(render('/transactions', false, cachedAt + 1)).not.toBeNull();
        // It only adds them up, and says that it is updating.
        expect(render('/dashboard', true, cachedAt + 1)).not.toBeNull();
    });

    it('never renders a page for another user', () => {
        expect(
            cachedPageForVisit(
                makeVisit('/dashboard'),
                makePage(
                    { url: '/cashflow' },
                    {
                        auth: {
                            user: { id: BOB, current_space_id: 'space-1' },
                        },
                    },
                ),
                cache,
                true,
            ),
        ).toBeNull();
    });
});
