import { afterEach, describe, expect, it, vi } from 'vitest';
import type { CachedPage } from './page-cache';

const USER = { id: 'user-1', current_space_id: 'space-1' };
const SHARED = ['errors', 'flash', 'auth'];

type Listener = (event: { detail: Record<string, unknown> }) => void;

function page(component: string, url: string, props = {}, extra = {}) {
    return {
        component,
        url,
        version: 'v1',
        flash: {},
        rescuedProps: [],
        sharedProps: SHARED,
        props: { errors: {}, flash: {}, auth: { user: USER }, ...props },
        ...extra,
    };
}

const DEFERRED = { deferredProps: { default: ['netWorth'] } };

function visit(id: string, url: string, overrides = {}) {
    return {
        id,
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
    } as Record<string, unknown>;
}

async function install() {
    vi.resetModules();

    const listeners: Record<string, Listener> = {};
    const rows = new Map<string, CachedPage>();
    /** The row of whoever is signed in, which is no page. */
    const sessions = new Map<string, CachedPage>();
    const router = {
        on: (name: string, callback: Listener) => {
            listeners[name] = callback;

            return () => delete listeners[name];
        },
        replace: vi.fn(),
        push: vi.fn(),
        visit: vi.fn(),
        cancelAll: vi.fn(),
        flush: vi.fn(),
        flushAll: vi.fn(),
    };
    const table = {
        where: () => ({
            startsWith: (prefix: string) => ({
                toArray: async () =>
                    [...rows.values()].filter((row) =>
                        row.key.startsWith(prefix),
                    ),
            }),
            notEqual: (userId: string) => ({
                count: async () =>
                    [...rows.values()].filter((row) => row.user_id !== userId)
                        .length,
            }),
        }),
        count: async () => rows.size,
        get: async (key: string) => sessions.get(key),
        put: async (row: CachedPage) =>
            void (row.key === 'session' ? sessions : rows).set(row.key, row),
        bulkDelete: async (keys: string[]) =>
            keys.forEach((key) => rows.delete(key)),
        clear: async () => {
            rows.clear();
            sessions.clear();
        },
    };

    vi.doMock('@inertiajs/react', () => ({ router }));
    vi.doMock('@/routes', () => ({ logout: { url: () => '/logout' } }));
    vi.doMock('../dexie-db', () => ({
        db: { inertia_pages: table },
        withDb: (operation: () => Promise<unknown>) => operation(),
    }));

    const {
        installOfflinePageCache,
        fillInitialPage,
        openFromDevice,
        forgetShownCopy,
        cachedJson,
        storeJson,
        refreshShownPage,
        isShowingCopy,
    } = await import('./install-offline-page-cache');
    const refreshes = await import('../page-refresh');
    const replaced = vi.spyOn(refreshes, 'announceCopyReplaced');
    const status = await import('./offline-status');

    installOfflinePageCache();

    const emit = (
        name: string,
        detail: Record<string, unknown>,
        preventDefault = () => {},
    ) => listeners[name]?.({ detail, preventDefault } as never);

    const fill = (initial: ReturnType<typeof page>) =>
        fillInitialPage(initial as never);

    return {
        emit,
        rows,
        sessions,
        router,
        status,
        table,
        fill,
        open: (shell: ReturnType<typeof page>) =>
            openFromDevice(shell as never) as Promise<ReturnType<typeof page>>,
        forgetShownCopy,
        cachedJson,
        storeJson,
        refreshShownPage,
        isShowingCopy,
        replaced,
    };
}

const CACHED_AT = 1_000;

/** The stored copy of a complete dashboard. */
function dashboardRow(overrides: Partial<CachedPage> = {}): CachedPage {
    return {
        key: 'user-1:space-1:/dashboard',
        user_id: 'user-1',
        component: 'dashboard',
        props: { netWorth: [1], greeting: 'cached' },
        url: '/dashboard',
        version: 'v1',
        cached_at: CACHED_AT,
        ...overrides,
    };
}

/** The stored answer of a request a page made after mounting. */
function jsonRow(url: string): CachedPage {
    return dashboardRow({
        key: `user-1:space-1:${url}`,
        component: 'json',
        props: { answer: { net: 1 } } as never,
        url,
    });
}

function serviceWorkerHtml(cachedAt: number): void {
    document.head.innerHTML = `<meta name="wm-sw-cached-at" content="${cachedAt}">`;
}

/** The dashboard seen once, complete: its deferred group landed. */
async function seedDashboard(
    emit: Awaited<ReturnType<typeof install>>['emit'],
) {
    emit('navigate', {
        page: page('dashboard', '/dashboard', {}, DEFERRED),
        type: 'initial',
    });
    await vi.waitFor(() => Promise.resolve());
    emit('before', {
        visit: visit('deferred-1', '/dashboard', {
            async: true,
            preserveState: true,
            only: ['netWorth'],
            deferredProps: true,
        }),
    });
    emit('success', {
        page: page('dashboard', '/dashboard', { netWorth: [1] }, DEFERRED),
        visitId: 'deferred-1',
    });
}

describe('installOfflinePageCache', () => {
    afterEach(() => {
        vi.doUnmock('@inertiajs/react');
        vi.doUnmock('@/routes');
        vi.doUnmock('../dexie-db');
        document.head.innerHTML = '';
    });

    it('stores a main view once its deferred props arrive, without session props', async () => {
        const { emit, rows } = await install();

        await seedDashboard(emit);

        await vi.waitFor(() => expect(rows.size).toBe(1));
        expect([...rows.values()][0]).toMatchObject({
            key: 'user-1:space-1:/dashboard',
            props: { netWorth: [1] },
        });
        expect([...rows.values()][0].props).not.toHaveProperty('auth');
    });

    it('never stores a month under the URL of another', async () => {
        const { emit, rows } = await install();
        const loaded = '/cashflow?period=2026-10&period_type=month';
        const shown = '/cashflow?period=2026-11&period_type=month';
        emit('navigate', {
            page: page('dashboard', '/dashboard', {}, DEFERRED),
            type: 'initial',
        });
        await vi.waitFor(() => Promise.resolve());

        emit('navigate', { page: page('cashflow/index', loaded) });
        emit('before', {
            visit: visit('deferred', loaded, {
                async: true,
                only: ['forecastRestOfMonth'],
                deferredProps: true,
            }),
        });
        // The user stepped to November before the deferred props landed.
        emit('success', {
            page: page('cashflow/index', shown, { period: '2026-11' }),
            visitId: 'deferred',
        });

        await vi.waitFor(() => expect(rows.size).toBe(1));
        expect([...rows.keys()]).toEqual([`user-1:space-1:${shown}`]);
    });

    it('keeps the JSON a page asked for, for the user on screen', async () => {
        const { emit, rows, cachedJson, storeJson } = await install();
        storeJson('/api/a', { net: 1 });
        expect(rows.size).toBe(0);

        await seedDashboard(emit);
        storeJson('/api/a', { net: 1 });

        expect(cachedJson('/api/a')).toMatchObject({ answer: { net: 1 } });
        await vi.waitFor(() =>
            expect([...rows.keys()]).toContain('user-1:space-1:/api/a'),
        );
    });

    it('renders the cached page, then reports fresh once every prop is', async () => {
        const { emit, status } = await install();

        await seedDashboard(emit);
        emit('navigate', {
            page: page('cashflow/index', '/cashflow'),
            type: 'visit',
        });

        const dashboardVisit = visit('visit-1', '/dashboard');
        emit('before', { visit: dashboardVisit });

        expect(dashboardVisit.component).toBe('dashboard');
        expect(
            (dashboardVisit.pageProps as (c: object) => object)({
                auth: { user: USER, fresh: true },
            }),
        ).toMatchObject({ netWorth: [1], auth: { fresh: true } });

        const cachedPage = page('dashboard', '/dashboard', { netWorth: [1] });
        emit('navigate', {
            page: cachedPage,
            type: 'visit',
            visitId: 'visit-1',
        });
        expect(status.getOfflineStatus().cachedAt).not.toBeNull();

        // The fresh response lacks the deferred prop: filled from the cache.
        const fresh = page('dashboard', '/dashboard', {}, DEFERRED);
        emit('beforeUpdate', { page: fresh });
        expect(fresh.props).toMatchObject({ netWorth: [1] });
        emit('success', { page: fresh, visitId: 'visit-1' });
        expect(status.getOfflineStatus().cachedAt).not.toBeNull();

        emit('before', {
            visit: visit('deferred-2', '/dashboard', {
                async: true,
                preserveState: true,
                only: ['netWorth'],
                deferredProps: true,
            }),
        });
        emit('success', {
            page: page('dashboard', '/dashboard', { netWorth: [2] }, DEFERRED),
            visitId: 'deferred-2',
        });
        expect(status.getOfflineStatus().cachedAt).toBeNull();
    });

    it('still lets Inertia ask for the deferred props of a prefetched click', async () => {
        const { emit, router } = await install();

        await seedDashboard(emit);
        emit('navigate', {
            page: page('Accounts/Index', '/accounts'),
            type: 'visit',
        });

        // Inertia's prefetch cache, holding the response the click will use.
        const prefetched = {
            ...page('dashboard', '/dashboard'),
            deferredProps: { default: ['netWorth'] },
        };
        const prefetchCache = new Map([['/dashboard', prefetched]]);
        router.flush.mockImplementation((url: string) =>
            prefetchCache.delete(url),
        );

        const click = visit('visit-1', '/dashboard');
        emit('before', { visit: click });
        expect(click.component).toBe('dashboard');
        emit('navigate', {
            page: page('dashboard', '/dashboard', { netWorth: [1] }),
            type: 'visit',
            visitId: 'visit-1',
        });
        emit('beforeUpdate', { page: prefetched });
        expect(prefetched.props).toMatchObject({ netWorth: [1] });

        // What Inertia does next (updateCachedOncePropsFromCurrentPage): drop
        // the deferred props that already have a value from what it caches.
        prefetchCache.forEach(({ deferredProps, props }) => {
            deferredProps.default = deferredProps.default.filter(
                (key) => !(key in props),
            );
        });
        expect(prefetched.deferredProps).toEqual({ default: ['netWorth'] });
    });

    it('keeps the cached page and its age when the refresh dies offline', async () => {
        const { emit, status } = await install();

        await seedDashboard(emit);
        emit('navigate', {
            page: page('cashflow/index', '/cashflow'),
            type: 'visit',
        });
        emit('before', { visit: visit('visit-1', '/dashboard') });
        emit('navigate', {
            page: page('dashboard', '/dashboard', { netWorth: [1] }),
            type: 'visit',
            visitId: 'visit-1',
        });
        emit('networkError', {
            error: { url: `${window.location.origin}/dashboard` },
        });
        emit('finish', { visit: { id: 'visit-1' } });

        expect(status.getOfflineStatus()).toMatchObject({ isOnline: false });
        expect(status.getOfflineStatus().cachedAt).not.toBeNull();
        expect(status.isRevalidatingCachedPage('/dashboard')).toBe(true);
    });

    describe('when the connection comes back', () => {
        /** A dashboard shown from the cache, whose refresh died offline. */
        async function showCachedDashboard() {
            const app = await install();
            await seedDashboard(app.emit);
            app.emit('navigate', {
                page: page('cashflow/index', '/cashflow'),
                type: 'visit',
            });
            app.emit('before', { visit: visit('visit-1', '/dashboard') });
            app.emit('navigate', {
                page: page('dashboard', '/dashboard', { netWorth: [1] }),
                type: 'visit',
                visitId: 'visit-1',
            });
            app.emit('finish', { visit: { id: 'visit-1' } });

            return app;
        }

        /** What Inertia does with a visit of ours. */
        function send({ emit, router }: Awaited<ReturnType<typeof install>>) {
            const options = router.visit.mock.lastCall?.[1];
            const finish = (end = {}) => {
                emit('finish', { visit: { id: 'refresh' } });
                options.onFinish({
                    cancelled: false,
                    interrupted: false,
                    ...end,
                });
            };
            const cancel = vi.fn(() => finish({ cancelled: true }));

            emit('before', { visit: visit('refresh', '/dashboard') });
            options.onCancelToken({ cancel });

            return { cancel, finish };
        }

        function openDialog(): HTMLElement {
            const dialog = document.createElement('div');
            dialog.setAttribute('role', 'dialog');
            dialog.dataset.state = 'open';
            document.body.append(dialog);

            return dialog;
        }

        const reconnect = () => window.dispatchEvent(new Event('online'));
        const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

        afterEach(() => {
            document.body.innerHTML = '';
        });

        it('refreshes the page right away, once', async () => {
            const app = await showCachedDashboard();

            reconnect();
            expect(app.router.visit).toHaveBeenCalledOnce();

            // A request that dies is not sent again until the next reconnect.
            send(app).finish();
            expect(app.router.visit).toHaveBeenCalledOnce();
        });

        it('waits for an open dialog to close', async () => {
            const { router, status } = await showCachedDashboard();
            const dialog = openDialog();

            reconnect();
            await settle();
            expect(router.visit).not.toHaveBeenCalled();
            expect(status.getOfflineStatus()).toMatchObject({ isOnline: true });
            expect(status.getOfflineStatus().cachedAt).not.toBeNull();

            dialog.dataset.state = 'closed';
            await vi.waitFor(() => expect(router.visit).toHaveBeenCalledOnce());
        });

        it('drops the request when a dialog opens meanwhile, and repeats it after', async () => {
            const app = await showCachedDashboard();

            reconnect();
            const { cancel } = send(app);
            const dialog = openDialog();
            await vi.waitFor(() => expect(cancel).toHaveBeenCalledOnce());
            expect(app.router.visit).toHaveBeenCalledOnce();

            dialog.remove();
            await vi.waitFor(() =>
                expect(app.router.visit).toHaveBeenCalledTimes(2),
            );
        });

        it('waits for a field being typed in, not for an empty one', async () => {
            const { router } = await showCachedDashboard();
            const field = document.createElement('input');
            field.value = 'groceries';
            document.body.append(field);
            field.focus();

            reconnect();
            await settle();
            expect(router.visit).not.toHaveBeenCalled();

            field.value = '';
            field.dispatchEvent(new Event('input', { bubbles: true }));
            await vi.waitFor(() => expect(router.visit).toHaveBeenCalledOnce());
        });

        it('repeats the request another visit interrupted', async () => {
            const app = await showCachedDashboard();
            reconnect();
            const { finish } = send(app);

            app.emit('before', {
                visit: visit('save', '/accounts/order', { method: 'patch' }),
            });
            finish({ interrupted: true });
            expect(app.router.visit).toHaveBeenCalledOnce();

            app.emit('finish', { visit: { id: 'save' } });
            expect(app.router.visit).toHaveBeenCalledTimes(2);
        });

        it('is not held back by a prefetched click that never finished', async () => {
            const { emit, router } = await showCachedDashboard();
            emit('before', { visit: visit('abandoned', '/accounts') });

            reconnect();

            expect(router.visit).toHaveBeenCalledOnce();
        });

        it('replaces the request in flight when the connection flaps', async () => {
            const app = await showCachedDashboard();
            reconnect();
            const { cancel } = send(app);

            reconnect();

            expect(cancel).toHaveBeenCalledOnce();
            expect(app.router.visit).toHaveBeenCalledTimes(2);
        });

        it('still refreshes after a save that kept the page mounted', async () => {
            const { emit, router } = await showCachedDashboard();
            const dialog = openDialog();
            reconnect();

            emit('before', {
                visit: visit('save', '/dashboard', {
                    method: 'post',
                    preserveState: true,
                }),
            });
            emit('success', {
                page: page('dashboard', '/dashboard'),
                visitId: 'save',
            });
            emit('finish', { visit: { id: 'save' } });
            dialog.remove();

            await vi.waitFor(() => expect(router.visit).toHaveBeenCalledOnce());
        });

        it('waits for a save sent through axios as the dialog closed', async () => {
            const { router } = await showCachedDashboard();
            // As Inertia does on sending: it says that one is in flight.
            router.visit.mockImplementation((_url, { onCancelToken }) =>
                onCancelToken({ cancel: vi.fn() }),
            );
            const dialog = openDialog();
            reconnect();

            let respond = () => {};
            const { default: axios } = await import('axios');
            const save = axios.patch('/transactions/1', null, {
                adapter: (config) =>
                    new Promise((resolve) => {
                        respond = () =>
                            resolve({
                                config,
                                data: null,
                                headers: {},
                                status: 200,
                                statusText: 'OK',
                            });
                    }),
            });
            dialog.remove();
            await settle();
            expect(router.visit).not.toHaveBeenCalled();

            respond();
            await save;
            await vi.waitFor(() => expect(router.visit).toHaveBeenCalledOnce());
        });

        it('does not abort the save that closed the dialog', async () => {
            const { emit, router } = await showCachedDashboard();
            const dialog = openDialog();
            reconnect();

            emit('before', {
                visit: visit('save', '/accounts', { method: 'post' }),
            });
            dialog.remove();
            await settle();
            expect(router.visit).not.toHaveBeenCalled();

            emit('finish', { visit: { id: 'save' } });
            expect(router.visit).toHaveBeenCalledOnce();
        });

        it('forgets the refresh when the user moves to another page', async () => {
            const { emit, router } = await showCachedDashboard();
            const dialog = openDialog();
            reconnect();

            emit('navigate', {
                page: page('settings', '/settings'),
                type: 'visit',
            });
            dialog.remove();
            await settle();

            expect(router.visit).not.toHaveBeenCalled();
        });
    });

    it('opens the offline page for a view without a copy, only while the app is offline', async () => {
        const { emit, router, status } = await install();
        // Some browsers say so wrongly: what counts is what the app found out.
        const onLine = vi
            .spyOn(navigator, 'onLine', 'get')
            .mockReturnValue(false);
        await seedDashboard(emit);

        emit('before', { visit: visit('online', '/budgets') });
        expect(router.push).not.toHaveBeenCalled();

        onLine.mockReturnValue(true);
        status.setRequestFailed(true);
        emit('before', {
            visit: visit('prefetch', '/budgets', { prefetch: true }),
        });
        emit('before', {
            visit: visit('save', '/budgets', { method: 'post' }),
        });
        expect(router.push).not.toHaveBeenCalled();

        emit('before', { visit: visit('click', '/budgets') });
        expect(router.push).toHaveBeenCalledOnce();

        const [pushed] = router.push.mock.calls[0];
        expect(pushed).toMatchObject({ component: 'offline', url: '/budgets' });
        expect(pushed.props({ auth: { user: USER } })).toMatchObject({
            auth: { user: USER },
            views: [{ component: 'dashboard', url: '/dashboard' }],
        });
        onLine.mockRestore();
    });

    it('stores a new budget once its poll finds its transactions', async () => {
        const { emit, rows } = await install();
        const budget = (processing_historical: boolean) =>
            page('budgets/show', '/budgets/1', {
                currentPeriod: { processing_historical },
            });
        emit('navigate', { page: budget(true), type: 'initial' });
        await vi.waitFor(() => Promise.resolve());

        for (const [id, isProcessing] of [
            ['poll-1', true],
            ['poll-2', false],
        ] as const) {
            expect(rows.size).toBe(0);
            emit('before', {
                visit: visit(id, '/budgets/1', {
                    async: true,
                    preserveState: true,
                }),
            });
            emit('success', { page: budget(isProcessing), visitId: id });
        }

        await vi.waitFor(() => expect(rows.size).toBe(1));
    });

    it('ignores the success of an async request for a page already left', async () => {
        const { emit, status } = await install();

        await seedDashboard(emit);
        emit('navigate', {
            page: page('Accounts/Index', '/accounts'),
            type: 'visit',
        });
        emit('before', {
            visit: visit('reload-1', '/accounts', {
                async: true,
                preserveState: true,
            }),
        });
        emit('before', { visit: visit('visit-1', '/dashboard') });
        emit('navigate', {
            page: page('dashboard', '/dashboard', { netWorth: [1] }),
            type: 'visit',
            visitId: 'visit-1',
        });
        emit('success', {
            page: page('dashboard', '/dashboard', { netWorth: [1] }),
            visitId: 'reload-1',
        });

        expect(status.getOfflineStatus().cachedAt).not.toBeNull();
    });

    it('wipes the pages and the service worker caches on logout', async () => {
        const deleted: string[] = [];
        vi.stubGlobal('caches', {
            keys: async () => ['wm-shell-v1', 'wm-assets', 'other'],
            delete: async (name: string) => void deleted.push(name),
        });
        const { emit, rows } = await install();

        await seedDashboard(emit);
        await vi.waitFor(() => expect(rows.size).toBe(1));
        emit('before', {
            visit: visit('logout', '/logout', { method: 'post' }),
        });

        await vi.waitFor(() => expect(rows.size).toBe(0));
        expect(deleted).toEqual(['wm-shell-v1', 'wm-assets']);
        vi.unstubAllGlobals();
    });

    it('swaps in the stored page for HTML the service worker served, then refreshes', async () => {
        const first = await install();
        await seedDashboard(first.emit);
        await vi.waitFor(() => expect(first.rows.size).toBe(1));
        const stored = [...first.rows.values()];

        document.head.innerHTML = '<meta name="wm-sw-cached-at" content="5">';
        const { emit, rows, router, status } = await install();
        stored.forEach((row) => rows.set(row.key, row));

        emit('navigate', {
            page: page('dashboard', '/dashboard', {}, DEFERRED),
            type: 'initial',
        });
        expect(status.getOfflineStatus().cachedAt).toBe(5);

        await vi.waitFor(() => expect(router.visit).toHaveBeenCalled());
        const { props } = router.replace.mock.calls[0][0];
        expect(props({ auth: { user: USER } })).toMatchObject({
            netWorth: [1],
            auth: { user: USER },
        });
    });

    it('drops the worker pages before the full load a deploy causes', async () => {
        const deleted: string[] = [];
        const assign = vi.fn();
        const realLocation = window.location;
        vi.stubGlobal('caches', {
            keys: async () => ['wm-pages-v2', 'wm-assets-v2', 'wm-data-v2'],
            delete: async (name: string) => void deleted.push(name),
        });
        Object.defineProperty(window, 'location', {
            configurable: true,
            value: {
                origin: realLocation.origin,
                href: `${realLocation.origin}/dashboard`,
                reload: assign,
            },
        });
        const { emit } = await install();
        const preventDefault = vi.fn();
        const location = {
            url: new URL(`${realLocation.origin}/dashboard`),
            versionChange: true,
        };

        // A poll that meets the new version: Inertia stays, so do we.
        emit('before', { visit: visit('poll', '/dashboard', { async: true }) });
        emit('location', location, preventDefault);
        expect(preventDefault).not.toHaveBeenCalled();

        emit('before', { visit: visit('revalidate', '/dashboard') });
        emit('location', location, preventDefault);

        expect(preventDefault).toHaveBeenCalledOnce();

        // The deferred group answered alongside gets its own 409: one load only.
        emit('location', location, preventDefault);
        expect(preventDefault).toHaveBeenCalledTimes(2);

        await vi.waitFor(() => expect(assign).toHaveBeenCalled());
        await new Promise((resolve) => setTimeout(resolve, 20));
        expect(assign).toHaveBeenCalledOnce();
        expect(deleted).toEqual(['wm-pages-v2']);

        Object.defineProperty(window, 'location', {
            configurable: true,
            value: realLocation,
        });
        vi.unstubAllGlobals();
    });

    describe('opening from the device', () => {
        const session: CachedPage = {
            key: 'session',
            user_id: 'user-1',
            component: 'session',
            props: {
                auth: { user: USER },
                translations: { Offline: 'Sin conexión' },
            } as never,
            url: '',
            version: 'v1',
            cached_at: CACHED_AT,
        };
        const transactions = dashboardRow({
            key: 'user-1:space-1:/transactions',
            component: 'transactions/index',
            props: { rows: [1] } as never,
            url: '/transactions',
        });

        function shell(reason: 'offline' | 'slow', url: string) {
            document.head.innerHTML = `<meta name="wm-sw-shell" content="${reason}">`;
            window.history.replaceState(null, '', url);

            return page('offline', '/offline', {
                auth: { user: null },
                translations: {},
            });
        }

        afterEach(() => {
            document.head.innerHTML = '';
            window.history.replaceState(null, '', '/');
        });

        async function installWith(...pages: CachedPage[]) {
            const installed = await install();
            installed.sessions.set(session.key, session);
            pages.forEach((row) => installed.rows.set(row.key, row));

            return installed;
        }

        // Asked for with the URL wanted, not that of the copy standing in, and
        // then starting over: it is another list.
        it.each([
            ['its own copy', '/transactions', {}, true],
            ['the plain copy', '/transactions?search=x', {}, false],
            [
                'a copy from before a deploy',
                '/transactions',
                { version: 'v0' },
                true,
            ],
        ])(
            'shows %s with the session it was seen in, then asks the server',
            async (_, url, overrides, preserveState) => {
                const { emit, open, fill, router, status } = await installWith(
                    dashboardRow(),
                    { ...transactions, ...overrides },
                );

                const opened = await open(shell('offline', url));
                expect(opened).toMatchObject({
                    component: 'transactions/index',
                    url: '/transactions',
                    version: 'v1',
                    props: { ...session.props, rows: [1] },
                });

                await fill(opened);
                emit('navigate', { page: opened, type: 'initial' });
                expect(status.getOfflineStatus().cachedAt).toBe(CACHED_AT);
                expect(window.location.search).toBe('');
                expect(router.visit).toHaveBeenCalledWith(
                    expect.stringMatching(
                        new RegExp(`${url.replace('?', '\\?')}$`),
                    ),
                    expect.objectContaining({ preserveState }),
                );
            },
        );

        describe('as the copy of another filter', () => {
            async function openFiltered() {
                const app = await installWith(transactions);
                const opened = await app.open(
                    shell('offline', '/transactions?search=x'),
                );
                await app.fill(opened);
                app.emit('navigate', { page: opened, type: 'initial' });

                return app;
            }

            const lastVisit = ({
                router,
            }: Awaited<ReturnType<typeof install>>) =>
                router.visit.mock.lastCall as [string, Record<string, unknown>];

            it.each([
                ['the user comes back', true],
                ['the connection does', false],
            ])('still asks for the one wanted when %s', async (_, isNews) => {
                const app = await openFiltered();
                // The first request found no connection.
                app.router.visit.mock.calls[0][1].onFinish({
                    cancelled: false,
                    interrupted: false,
                });

                if (isNews) {
                    app.refreshShownPage();
                } else {
                    window.dispatchEvent(new Event('online'));
                }

                expect(app.router.visit).toHaveBeenCalledTimes(2);
                expect(lastVisit(app)[0]).toBe('/transactions?search=x');
                expect(lastVisit(app)[1]).toMatchObject({
                    preserveState: false,
                });
            });

            it('keeps the copy on screen when that finds no connection', async () => {
                const app = await openFiltered();
                app.status.setBrowserOnline(false);

                app.emit('before', {
                    visit: visit('refresh', '/transactions?search=x'),
                });

                expect(app.router.push).not.toHaveBeenCalled();
            });

            it('asks for the page on screen once the answer has landed', async () => {
                const app = await openFiltered();
                const fresh = page(
                    'transactions/index',
                    '/transactions?search=x',
                );
                app.emit('before', { visit: visit('fresh', fresh.url) });
                window.history.replaceState(null, '', fresh.url);
                app.emit('success', { page: fresh, visitId: 'fresh' });
                window.history.replaceState(null, '', '/transactions?search=y');

                app.refreshShownPage();

                expect(lastVisit(app)[0]).toMatch(/search=y$/);
                expect(lastVisit(app)[1]).toMatchObject({
                    preserveState: true,
                });
            });

            it('forgets it when the user goes somewhere else', async () => {
                const app = await openFiltered();
                window.history.replaceState(null, '', '/dashboard');
                app.emit('navigate', {
                    page: page('dashboard', '/dashboard'),
                    type: 'visit',
                });

                app.refreshShownPage();

                expect(lastVisit(app)[0]).toMatch(/\/dashboard$/);
            });
        });

        it('says there is no copy, and which views have one', async () => {
            const { open, rows, status } = await installWith(
                dashboardRow(),
                transactions,
                jsonRow('/api/a'),
            );

            const opened = await open(shell('offline', '/budgets'));

            expect(opened).toMatchObject({
                component: 'offline',
                url: '/budgets',
                props: {
                    ...session.props,
                    views: [
                        { component: 'dashboard', url: '/dashboard' },
                        {
                            component: 'transactions/index',
                            url: '/transactions',
                        },
                    ],
                },
            });
            expect(status.getOfflineStatus().isOnline).toBe(false);
            expect(rows.size).toBe(3);
        });

        it('stays offline while a proxy says the server is down', async () => {
            const { emit, open, fill, router, status } =
                await installWith(dashboardRow());
            const opened = await open(shell('offline', '/dashboard'));
            await fill(opened);
            emit('navigate', { page: opened, type: 'initial' });
            router.visit.mock.calls[0][1].onCancelToken({ cancel: vi.fn() });

            expect(emit('httpException', { response: { status: 502 } })).toBe(
                false,
            );
            expect(status.getOfflineStatus().isOnline).toBe(false);
        });

        it('leaves a page from the server as it came', async () => {
            const { open } = await installWith(dashboardRow());
            const fresh = page('dashboard', '/dashboard');

            expect(await open(fresh)).toBe(fresh);
        });

        it('shows the figures in the currency they were stored in', async () => {
            const { open } = await installWith({
                ...dashboardRow(),
                currency: 'GBP',
            });

            expect(await open(shell('offline', '/dashboard'))).toMatchObject({
                props: { auth: { user: { currency_code: 'GBP' } } },
            });
        });

        it.each([[true], [false]])(
            'forgets a copy that crashed the page (once mounted: %s)',
            async (isMounted) => {
                const { emit, open, fill, rows, forgetShownCopy } =
                    await installWith(dashboardRow());
                const opened = await open(shell('offline', '/dashboard'));
                await fill(opened);

                if (isMounted) {
                    emit('navigate', { page: opened, type: 'initial' });
                }

                forgetShownCopy();

                expect(rows.size).toBe(0);
            },
        );

        it('keeps the session beside the pages, and wipes it with them', async () => {
            const { emit, rows, sessions } = await install();

            await seedDashboard(emit);
            await vi.waitFor(() => expect(rows.size).toBe(1));
            expect(sessions.get('session')).toMatchObject({
                user_id: 'user-1',
                props: { auth: { user: USER } },
            });

            emit('before', {
                visit: visit('logout', '/logout', { method: 'post' }),
            });
            await vi.waitFor(() => expect(sessions.size).toBe(0));
        });
    });

    describe('before the first render', () => {
        const freshDashboard = () =>
            page('dashboard', '/dashboard', { greeting: 'fresh' }, DEFERRED);

        it('fills the deferred props the server HTML lacks, stale until they land', async () => {
            const { emit, rows, router, status, fill } = await install();
            const initial = freshDashboard();
            rows.set('row', dashboardRow());

            await fill(initial);

            expect(initial.props).toMatchObject({
                netWorth: [1],
                greeting: 'fresh',
            });

            emit('navigate', { page: initial, type: 'initial' });
            expect(status.getOfflineStatus().cachedAt).toBe(CACHED_AT);
            // Inertia asks for the deferred props by itself.
            expect(router.visit).not.toHaveBeenCalled();

            // A plain partial reload, as the retry of a lost request is.
            emit('before', {
                visit: visit('retry', '/dashboard', {
                    async: true,
                    preserveState: true,
                    only: ['netWorth'],
                }),
            });
            emit('success', {
                page: page('dashboard', '/dashboard', { netWorth: [2] }),
                visitId: 'retry',
            });
            expect(status.getOfflineStatus().cachedAt).toBeNull();
        });

        it.each([
            ['older', CACHED_AT + 1, 'html'],
            ['newer', CACHED_AT - 1, 'cached'],
        ])(
            'completes the service worker HTML from an %s copy and refreshes it in place',
            async (_, htmlCachedAt, greeting) => {
                serviceWorkerHtml(htmlCachedAt);
                const { emit, rows, router, status, fill } = await install();
                const initial = page(
                    'dashboard',
                    '/dashboard',
                    { greeting: 'html' },
                    DEFERRED,
                );
                rows.set('row', dashboardRow());

                await fill(initial);

                expect(initial.props).toMatchObject({
                    netWorth: [1],
                    greeting,
                    auth: { user: USER },
                });

                emit('navigate', { page: initial, type: 'initial' });
                expect(status.getOfflineStatus().cachedAt).toBe(CACHED_AT);
                expect(router.replace).not.toHaveBeenCalled();
                expect(router.visit).toHaveBeenCalledExactlyOnceWith(
                    window.location.href,
                    expect.objectContaining({ preserveState: true }),
                );
            },
        );

        it.each([
            ['user', { user_id: 'user-2' }],
            ['space', { key: 'user-1:space-2:/dashboard' }],
            ['URL', { key: 'user-1:space-1:/dashboard?dashboard=2' }],
            ['version', { version: 'v0' }],
        ])('ignores a copy of another %s', async (_, overrides) => {
            const { rows, fill } = await install();
            const initial = freshDashboard();
            rows.set('row', dashboardRow(overrides));

            await fill(initial);

            expect(initial.props).not.toHaveProperty('netWorth');
        });

        it.each([
            ['account', { accounts: [{ id: 'a' }, { id: 'new' }] }],
            ['widget', { selectedDashboard: { widgets: ['new'] } }],
        ])('ignores a copy that lacks a new %s', async (_, freshProps) => {
            const { rows, fill } = await install();
            const initial = page(
                'dashboard',
                '/dashboard',
                freshProps,
                DEFERRED,
            );
            rows.set(
                'row',
                dashboardRow({
                    props: { netWorth: [1], accounts: [{ id: 'a' }] },
                }),
            );

            await fill(initial);

            expect(initial.props).not.toHaveProperty('netWorth');
        });

        it('has the stored JSON of cashflow ready, and keeps it mounted', async () => {
            serviceWorkerHtml(CACHED_AT);
            const { emit, rows, router, fill, cachedJson } = await install();
            const initial = page('cashflow/index', '/cashflow');
            rows.set('json', jsonRow('/api/cashflow/summary?from=2026-12-01'));

            await fill(initial);

            expect(cachedJson('/api/cashflow/summary?from=2026-12-01')).toEqual(
                { answer: { net: 1 }, cachedAt: CACHED_AT },
            );
            expect(
                cachedJson('/api/cashflow/summary?from=2026-11-01'),
            ).toBeUndefined();

            emit('navigate', { page: initial, type: 'initial' });
            await vi.waitFor(() =>
                expect(router.visit).toHaveBeenCalledWith(
                    window.location.href,
                    expect.objectContaining({ preserveState: true }),
                ),
            );
        });

        it.each([
            ['another version', { version: 'v0' }],
            [
                'another currency',
                { props: { answer: { net: 1 }, currency: 'JPY' } as never },
            ],
            ['another user', { user_id: 'user-2', key: 'user-2:-:/api/a' }],
        ])('ignores the stored JSON of %s', async (_, overrides) => {
            const { rows, fill, cachedJson } = await install();
            rows.set('json', { ...jsonRow('/api/a'), ...overrides });

            await fill(page('cashflow/index', '/cashflow'));

            expect(cachedJson('/api/a')).toBeUndefined();
        });

        it('still renders when the copy is unreadable', async () => {
            const { rows, fill } = await install();
            const initial = freshDashboard();
            rows.set('row', dashboardRow({ props: null as never }));

            await expect(fill(initial)).resolves.toBeUndefined();
            expect(initial.props).not.toHaveProperty('netWorth');
        });

        it('renders without the copy when IndexedDB does not answer in time', async () => {
            const { rows, table, fill } = await install();
            const initial = freshDashboard();
            rows.set('row', dashboardRow());
            table.where = (() => ({
                notEqual: () => ({ count: () => new Promise(() => {}) }),
            })) as never;
            vi.useFakeTimers();

            const filling = fill(initial);
            await vi.advanceTimersByTimeAsync(150);
            await filling;
            vi.useRealTimers();

            expect(initial.props).not.toHaveProperty('netWorth');
        });
    });
});

describe('the fresh page landing on a copy of it', () => {
    afterEach(() => localStorage.clear());

    const rows = (...ids: string[]) =>
        page('transactions/index', '/transactions', { rows: ids });

    /** The transactions, seen before, opened again from the menu. */
    async function showCopy() {
        const app = await install();
        app.emit('navigate', { page: rows('old'), type: 'initial' });
        await vi.waitFor(() => expect(app.rows.size).toBe(1));
        app.emit('navigate', { page: page('settings', '/settings') });
        const opening = visit('open', '/transactions');
        app.emit('before', { visit: opening });
        expect(opening.component).toBe('transactions/index');
        app.emit('navigate', { page: rows('old'), visitId: 'open' });

        return app;
    }

    const save = async (respond: Promise<void>) => {
        const { default: axios } = await import('axios');

        return axios.patch('/transactions/1', null, {
            adapter: async (config) => {
                await respond;

                return {
                    config,
                    data: null,
                    headers: {},
                    status: 200,
                    statusText: 'OK',
                };
            },
        });
    };

    it('tells the page, once, that what it holds is old', async () => {
        const app = await showCopy();
        expect(app.isShowingCopy()).toBe(true);

        const fresh = rows('new');
        app.emit('success', { page: fresh, visitId: 'open' });

        expect(app.replaced).toHaveBeenCalledExactlyOnceWith(fresh.props);
        expect(app.isShowingCopy()).toBe(false);
    });

    it('asks again when the user saved something meanwhile', async () => {
        const app = await showCopy();
        await save(Promise.resolve());

        app.emit('success', { page: rows('new'), visitId: 'open' });
        app.emit('finish', { visit: { id: 'open' } });

        expect(app.replaced).not.toHaveBeenCalled();
        await vi.waitFor(() =>
            expect(app.router.visit).toHaveBeenCalledExactlyOnceWith(
                window.location.href,
                expect.objectContaining({ preserveState: true }),
            ),
        );
    });

    it('asks again when another visit cut the request, not when it failed', async () => {
        const end = { cancelled: false, interrupted: false };
        const cut = await showCopy();
        cut.emit('finish', {
            visit: { ...end, id: 'open', interrupted: true },
        });
        expect(cut.router.visit).toHaveBeenCalledOnce();

        const failed = await showCopy();
        failed.emit('finish', { visit: { ...end, id: 'open' } });
        expect(failed.router.visit).not.toHaveBeenCalled();
    });

    it('holds the request while the user types, and repeats it after', async () => {
        const app = await showCopy();
        const dialog = document.createElement('div');
        dialog.setAttribute('role', 'dialog');
        dialog.dataset.state = 'open';
        document.body.append(dialog);
        await vi.waitFor(() =>
            expect(app.router.cancelAll).toHaveBeenCalledOnce(),
        );
        app.emit('finish', { visit: { id: 'open', cancelled: true } });
        expect(app.router.visit).not.toHaveBeenCalled();

        dialog.remove();
        await vi.waitFor(() => expect(app.router.visit).toHaveBeenCalledOnce());
    });

    it('never draws a copy asked for before a save, even after a reload', async () => {
        const first = await showCopy();
        await save(Promise.resolve());
        const copies = [...first.rows.entries()];

        const reloaded = await install();
        copies.forEach(([key, copy]) => reloaded.rows.set(key, copy));
        reloaded.emit('navigate', {
            page: page('settings', '/settings'),
            type: 'initial',
        });
        await vi.waitFor(() => Promise.resolve());
        const opening = visit('reopen', '/transactions');
        reloaded.emit('before', { visit: opening });

        expect(copies).toHaveLength(1);
        expect(opening.component).toBeNull();
    });

    it('stamps a copy with when it was asked for, not when it landed', async () => {
        const now = vi.spyOn(Date, 'now').mockReturnValue(1_000);
        const app = await install();
        app.emit('navigate', { page: page('settings', '/settings') });
        app.emit('before', { visit: visit('open', '/transactions') });
        now.mockReturnValue(5_000);
        app.emit('navigate', { page: rows('a'), visitId: 'open' });
        app.emit('success', { page: rows('a'), visitId: 'open' });

        await vi.waitFor(() => expect(app.rows.size).toBe(1));
        expect([...app.rows.values()][0].cached_at).toBe(1_000);
        now.mockRestore();
    });

    it('is not taken for a copy while the fresh page on screen is refreshed', async () => {
        const app = await install();
        app.emit('navigate', { page: rows('a'), type: 'initial' });

        app.refreshShownPage();

        expect(app.status.getOfflineStatus().cachedAt).not.toBeNull();
        expect(app.isShowingCopy()).toBe(false);
    });
});

describe('refreshing the page on screen for news of its banks', () => {
    const show = async (component: string, url: string) => {
        const app = await install();
        app.emit('navigate', {
            page: page(component, url, { netWorth: [1] }),
            type: 'initial',
        });

        return app;
    };

    it('asks for it in place, keeping its deferred figures on screen', async () => {
        const app = await show('dashboard', '/dashboard');

        app.refreshShownPage();

        expect(app.router.flushAll).toHaveBeenCalledOnce();
        expect(app.router.visit).toHaveBeenCalledOnce();
        expect(app.router.visit.mock.calls[0][1]).toMatchObject({
            preserveState: true,
            preserveScroll: true,
            replace: true,
        });

        const fresh = page('dashboard', '/dashboard', {}, DEFERRED);
        app.emit('beforeUpdate', { page: fresh });
        expect(fresh.props).toMatchObject({ netWorth: [1] });
    });

    it('waits for an open dialog to close', async () => {
        const app = await show('dashboard', '/dashboard');
        const dialog = document.createElement('div');
        dialog.setAttribute('role', 'dialog');
        dialog.dataset.state = 'open';
        document.body.append(dialog);

        app.refreshShownPage();
        expect(app.router.visit).not.toHaveBeenCalled();
        expect(app.status.getOfflineStatus().cachedAt).toBeNull();

        dialog.remove();
        await vi.waitFor(() => expect(app.router.visit).toHaveBeenCalledOnce());
    });

    it('says nothing of a refresh that failed: the page is as fresh as it was', async () => {
        const app = await show('dashboard', '/dashboard');

        app.refreshShownPage();
        const options = app.router.visit.mock.calls[0][1];
        options.onCancelToken({ cancel: vi.fn() });
        expect(app.status.getOfflineStatus().cachedAt).not.toBeNull();
        expect(app.emit('httpException', { response: { status: 500 } })).toBe(
            false,
        );
        options.onFinish({ cancelled: false, interrupted: false });

        expect(app.status.getOfflineStatus().cachedAt).toBeNull();
        expect(
            app.emit('httpException', { response: { status: 500 } }),
        ).toBeUndefined();
    });

    it('still asks for it in place when the connection flaps meanwhile', async () => {
        const app = await show('dashboard', '/dashboard');
        app.refreshShownPage();
        const options = app.router.visit.mock.calls[0][1];
        const cancel = vi.fn(() =>
            options.onFinish({ cancelled: true, interrupted: false }),
        );
        options.onCancelToken({ cancel });

        window.dispatchEvent(new Event('online'));

        expect(cancel).toHaveBeenCalledOnce();
        expect(app.router.visit).toHaveBeenCalledTimes(2);
        expect(app.router.visit.mock.lastCall?.[1]).toMatchObject({
            preserveState: true,
        });
    });

    it('catches up a page that history brings back from before the news', async () => {
        const now = vi.spyOn(Date, 'now').mockReturnValue(1_000);
        const app = await show('dashboard', '/dashboard');
        const goTo = (component: string, url: string, type: string) =>
            app.emit('navigate', { page: page(component, url), type });

        goTo('settings/profile', '/settings/profile', 'push');
        now.mockReturnValue(2_000);
        app.refreshShownPage();
        expect(app.router.visit).not.toHaveBeenCalled();

        goTo('dashboard', '/dashboard', 'history');
        expect(app.router.visit).toHaveBeenCalledOnce();

        now.mockReturnValue(3_000);
        goTo('transactions/index', '/transactions', 'push');
        goTo('settings/profile', '/settings/profile', 'push');
        goTo('transactions/index', '/transactions', 'history');
        expect(app.router.visit).toHaveBeenCalledOnce();
        now.mockRestore();
    });

    it('catches up a page that was on its way when the news came', async () => {
        const now = vi.spyOn(Date, 'now').mockReturnValue(1_000);
        const app = await show('dashboard', '/dashboard');
        const next = page('transactions/index', '/transactions');

        app.emit('before', { visit: visit('next', '/transactions') });
        now.mockReturnValue(2_000);
        app.refreshShownPage();
        expect(app.router.visit).not.toHaveBeenCalled();

        app.emit('navigate', { page: next, type: 'push', visitId: 'next' });
        app.emit('success', { page: next, visitId: 'next' });
        expect(app.router.visit).toHaveBeenCalledOnce();
        now.mockRestore();
    });

    it('leaves a page that is not about their money alone', async () => {
        const app = await show('settings/profile', '/settings/profile');

        app.refreshShownPage();

        expect(app.router.visit).not.toHaveBeenCalled();
    });
});
