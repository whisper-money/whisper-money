import { globSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const ORIGIN = 'https://app.test';

type Route = 'asset' | 'page' | 'document' | 'data' | null;

interface FakeRequest {
    method: string;
    url: string;
    mode: string;
    destination: string;
    cache: string;
    headers: Headers;
}

interface FakeEvent {
    request: FakeRequest;
    waitUntil: (promise: Promise<unknown>) => void;
    /** Waits for every background write the handler scheduled. */
    settle: () => Promise<void>;
}

type Manifest = Record<
    string,
    {
        file: string;
        css?: string[];
        imports?: string[];
        dynamicImports?: string[];
    }
>;

interface ServiceWorkerModule {
    mainViewAssets: (manifest: Manifest) => string[];
    precacheMainViews: () => Promise<boolean>;
    routeRequest: (request: FakeRequest, origin: string) => Route;
    handlePageStored: (page: {
        path: string;
        version: string;
    }) => Promise<void>;
    handlePageMissing: (page: { path: string }) => Promise<void>;
    handleDocument: (event: FakeEvent) => Promise<Response>;
    invalidatedCaches: (
        request: FakeRequest,
        origin: string,
    ) => 'user' | 'pages' | null;
    invalidateCaches: (what: 'user' | 'pages') => Promise<void>;
    insertMarker: (
        html: string,
        name: string,
        content: string | number,
    ) => string;
    isStorablePage: (response: Response) => boolean;
    handleAsset: (event: FakeEvent) => Promise<Response>;
    handlePage: (event: FakeEvent) => Promise<Response>;
    handleData: (event: FakeEvent) => Promise<Response>;
    deleteOldCaches: () => Promise<void>;
    CURRENT_CACHES: string[];
    ASSETS_CACHE: string;
    PAGES_CACHE: string;
    DATA_CACHE: string;
}

/** Evaluates public/sw.js as a plain script and hands back its functions. */
function loadServiceWorker(): ServiceWorkerModule {
    const source = readFileSync(
        resolve(__dirname, '../../public/sw.js'),
        'utf8',
    );

    return new Function(
        `${source}\nreturn { mainViewAssets, precacheMainViews, handlePageStored, handlePageMissing, routeRequest, invalidatedCaches, invalidateCaches, insertMarker, handleDocument, isStorablePage, handleAsset, handlePage, handleData, deleteOldCaches, CURRENT_CACHES, ASSETS_CACHE, PAGES_CACHE, DATA_CACHE };`,
    )() as ServiceWorkerModule;
}

function fakeRequest(
    path: string,
    overrides: Partial<Omit<FakeRequest, 'headers'>> & {
        headers?: Record<string, string>;
    } = {},
): FakeRequest {
    return {
        method: 'GET',
        mode: 'cors',
        destination: '',
        cache: 'default',
        ...overrides,
        url: path.startsWith('http') ? path : `${ORIGIN}${path}`,
        headers: new Headers(overrides.headers ?? {}),
    };
}

function navigation(path: string, cache = 'default'): FakeRequest {
    return fakeRequest(path, {
        mode: 'navigate',
        destination: 'document',
        cache,
    });
}

function fakeEvent(request: FakeRequest): FakeEvent {
    const pending: Promise<unknown>[] = [];

    return {
        request,
        waitUntil: (promise) => pending.push(promise),
        settle: async () => {
            while (pending.length > 0) {
                await pending.shift();
            }
        },
    };
}

function htmlResponse(body: string, init: ResponseInit = {}): Response {
    return new Response(body, {
        status: 200,
        headers: { 'Content-Type': 'text/html; charset=UTF-8' },
        ...init,
    });
}

function jsonResponse(body: unknown, status = 200): Response {
    return new Response(JSON.stringify(body), {
        status,
        headers: { 'Content-Type': 'application/json' },
    });
}

function loginRedirect(): Response {
    const response = new Response(null, { status: 200 });
    Object.defineProperty(response, 'type', { value: 'opaqueredirect' });
    Object.defineProperty(response, 'status', { value: 0 });
    Object.defineProperty(response, 'clone', { value: () => response });

    return response;
}

type Stores = Map<string, Map<string, Response>>;

/** A Cache API stand-in keyed on the URL, enough for the worker's calls. */
function installFakeCaches(options: { failWrites?: boolean } = {}): Stores {
    const stores: Stores = new Map();
    const keyOf = (request: string | { url: string }) =>
        new URL(typeof request === 'string' ? request : request.url, ORIGIN)
            .href;
    const open = (name: string) => {
        if (!stores.has(name)) {
            stores.set(name, new Map());
        }

        const store = stores.get(name)!;

        return {
            match: async (request: string | FakeRequest) =>
                store.get(keyOf(request))?.clone(),
            put: async (request: string | FakeRequest, response: Response) => {
                if (options.failWrites) {
                    throw new DOMException(
                        'Quota exceeded',
                        'QuotaExceededError',
                    );
                }

                store.set(keyOf(request), response);
            },
            delete: async (request: string | { url: string }) =>
                store.delete(keyOf(request)),
            keys: async () => [...store.keys()].map((url) => ({ url })),
        };
    };

    vi.stubGlobal('caches', {
        open: async (name: string) => open(name),
        match: async (
            request: string | FakeRequest,
            { cacheName }: { cacheName: string },
        ) => open(cacheName).match(request),
        keys: async () => [...stores.keys()],
        delete: async (name: string) => stores.delete(name),
    });

    return stores;
}

function stubFetch(
    implementation: (url: string | FakeRequest) => Promise<Response>,
): ReturnType<typeof vi.fn> {
    const fetchMock = vi.fn(implementation);
    vi.stubGlobal('fetch', fetchMock);

    return fetchMock;
}

const offline = () => Promise.reject(new TypeError('Failed to fetch'));

describe('service worker', () => {
    let sw: ServiceWorkerModule;

    beforeEach(() => {
        vi.unstubAllGlobals();
        sw = loadServiceWorker();
    });

    describe('routeRequest', () => {
        it.each([
            '/dashboard',
            '/cashflow',
            '/forecast',
            '/transactions?page=2',
            '/accounts',
            '/accounts/0198c0de-1234-7abc-8def-001122334455',
        ])('caches the main view %s', (path) => {
            expect(sw.routeRequest(navigation(path), ORIGIN)).toBe('page');
        });

        it.each([
            '/login',
            '/settings/profile',
            '/transactions/categorize',
            '/accounts/1/edit',
            '/',
        ])('only steps in for %s when the network fails', (path) => {
            expect(sw.routeRequest(navigation(path), ORIGIN)).toBe('document');
        });

        it('leaves the frames of the widgets to the network', () => {
            const request = fakeRequest('/widgets/preview', {
                mode: 'navigate',
                destination: 'iframe',
            });

            expect(sw.routeRequest(request, ORIGIN)).toBeNull();
        });

        it('serves hashed build assets from the cache', () => {
            const request = fakeRequest('/build/assets/app-Ab12Cd.js', {
                destination: 'script',
            });

            expect(sw.routeRequest(request, ORIGIN)).toBe('asset');
        });

        it('never touches the Vite dev server or other origins', () => {
            const request = fakeRequest(
                'http://localhost:5173/resources/js/app.tsx',
                { destination: 'script' },
            );

            expect(sw.routeRequest(request, ORIGIN)).toBeNull();
        });

        it('keeps data GETs for the JSON fallback', () => {
            expect(
                sw.routeRequest(
                    fakeRequest('/dashboards/abc/widgets/data?from=2026-01-01'),
                    ORIGIN,
                ),
            ).toBe('data');
        });

        it('leaves Inertia requests to the frontend', () => {
            const request = fakeRequest('/dashboard', {
                headers: { 'X-Inertia': 'true' },
            });

            expect(sw.routeRequest(request, ORIGIN)).toBeNull();
        });

        it.each(['POST', 'PUT', 'PATCH', 'DELETE'])(
            'never touches %s',
            (method) => {
                expect(
                    sw.routeRequest(
                        fakeRequest('/api/transactions', { method }),
                        ORIGIN,
                    ),
                ).toBeNull();
            },
        );

        it.each([
            '/admin/users',
            '/logout',
            '/stripe/checkout',
            '/oauth/token',
            '/broadcasting/auth',
            '/sanctum/csrf-cookie',
            '/settings/billing',
        ])('keeps auth and billing data %s out of the cache', (path) => {
            expect(sw.routeRequest(fakeRequest(path), ORIGIN)).toBeNull();
        });

        it('leaves images and other subresources alone', () => {
            const request = fakeRequest('/images/logo.png', {
                destination: 'image',
            });

            expect(sw.routeRequest(request, ORIGIN)).toBeNull();
        });
    });

    it('inserts the marker right after <head>', () => {
        expect(
            sw.insertMarker(
                '<html><head lang="es"><title>x</title></head></html>',
                'wm-sw-cached-at',
                1767225600000,
            ),
        ).toBe(
            '<html><head lang="es"><meta name="wm-sw-cached-at" content="1767225600000"><title>x</title></head></html>',
        );
    });

    it('only stores good HTML pages', () => {
        expect(sw.isStorablePage(htmlResponse('<html></html>'))).toBe(true);
        expect(sw.isStorablePage(htmlResponse('', { status: 500 }))).toBe(
            false,
        );
        expect(
            sw.isStorablePage(
                new Response('{}', {
                    headers: { 'Content-Type': 'application/json' },
                }),
            ),
        ).toBe(false);

        const redirected = htmlResponse('<html>login</html>');
        Object.defineProperty(redirected, 'redirected', { value: true });
        expect(sw.isStorablePage(redirected)).toBe(false);
    });

    it.each([
        ['opening a sign-in page', navigation('/login'), 'user'],
        ['signing in', fakeRequest('/login', { method: 'POST' }), 'user'],
        ['signing out', fakeRequest('/logout', { method: 'POST' }), 'user'],
        ['a save', fakeRequest('/accounts/1', { method: 'PATCH' }), 'pages'],
        ['opening a view', navigation('/dashboard'), null],
        ['reading data', fakeRequest('/api/transactions'), null],
        [
            'a read sent as a POST',
            fakeRequest('/api/converted-amounts', { method: 'POST' }),
            null,
        ],
        [
            'the report of a broken widget',
            fakeRequest('/widgets/1/errors', { method: 'POST' }),
            null,
        ],
        [
            'dev tooling',
            fakeRequest('/_boost/browser-logs', { method: 'POST' }),
            null,
        ],
        [
            'a write to another origin',
            fakeRequest('https://sentry.io/api/1/envelope/', {
                method: 'POST',
            }),
            null,
        ],
    ])('knows what %s makes of the caches', (_, request, expected) => {
        expect(sw.invalidatedCaches(request, ORIGIN)).toBe(expected);
    });

    it('names every cache wm-*', () => {
        expect(sw.CURRENT_CACHES.every((name) => name.startsWith('wm-'))).toBe(
            true,
        );
    });

    it('deletes the old whisper-money-v1 cache on activate', async () => {
        const stores = installFakeCaches();
        stores.set('whisper-money-v1', new Map());
        stores.set(sw.ASSETS_CACHE, new Map());

        await sw.deleteOldCaches();

        expect([...stores.keys()]).toEqual([sw.ASSETS_CACHE]);
    });

    describe('the app shell', () => {
        const SHELL = '<html><head></head>shell v1 v2</html>';

        /** What the app does on storing its copy of a page. */
        const keepShell = (version: string, path = '/dashboard') =>
            sw.handlePageStored({ path, version });

        /** A server with one build, whose every other page is `page`. */
        function serve(page: () => Promise<Response>) {
            return stubFetch(async (request) => {
                const path = new URL(
                    typeof request === 'string' ? request : request.url,
                    ORIGIN,
                ).pathname;

                if (path === '/build/manifest.json') {
                    return jsonResponse({
                        'resources/js/app.tsx': { file: 'assets/app.js' },
                    });
                }

                if (path === '/build/assets/app.js') {
                    return new Response('app');
                }

                return path === '/offline' ? htmlResponse(SHELL) : page();
            });
        }

        beforeEach(() => {
            installFakeCaches();
        });

        it('opens a view with no cached page, and any other, when offline', async () => {
            const fetchMock = serve(offline);
            await keepShell('v1');

            const view = await sw.handlePage(
                fakeEvent(navigation('/cashflow')),
            );
            const other = await sw.handleDocument(
                fakeEvent(navigation('/budgets')),
            );

            for (const response of [view, other]) {
                expect(await response.text()).toBe(
                    '<html><head><meta name="wm-sw-shell" content="offline"></head>shell v1 v2</html>',
                );
            }

            expect(fetchMock).toHaveBeenCalledWith(
                '/offline',
                expect.objectContaining({ credentials: 'omit' }),
            );
        });

        it('survives a write, which drops the pages', async () => {
            serve(async () => htmlResponse('<html><head></head>v1</html>'));
            await keepShell('v1');
            const first = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(first);
            await first.settle();

            await sw.invalidateCaches('pages');
            serve(offline);

            const served = await sw.handlePage(
                fakeEvent(navigation('/dashboard')),
            );
            expect(await served.text()).toContain('wm-sw-shell');
        });

        it('steps in when the server does not answer, but never on a reload', async () => {
            vi.useFakeTimers();

            try {
                serve(() => new Promise(() => {}));
                await keepShell('v1');

                const opening = sw.handlePage(
                    fakeEvent(navigation('/dashboard')),
                );
                let isReloaded = false;
                void sw
                    .handlePage(fakeEvent(navigation('/dashboard', 'reload')))
                    .then(() => (isReloaded = true));
                await vi.advanceTimersByTimeAsync(5_000);

                expect(await (await opening).text()).toContain(
                    'content="slow"',
                );
                expect(isReloaded).toBe(false);
            } finally {
                vi.useRealTimers();
            }
        });

        it('waits for a server that is slow when there is no copy to show', async () => {
            vi.useFakeTimers();

            try {
                serve(() => new Promise(() => {}));
                await keepShell('v1', '/accounts/1');
                await sw.handlePageMissing({ path: '/accounts/1' });

                let isOpen = false;
                for (const path of ['/dashboard', '/accounts/1']) {
                    void sw
                        .handlePage(fakeEvent(navigation(path)))
                        .then(() => (isOpen = true));
                }
                await vi.advanceTimersByTimeAsync(5_000);

                expect(isOpen).toBe(false);
            } finally {
                vi.useRealTimers();
            }
        });

        it('opens a view there is a copy of when a proxy says the server is down', async () => {
            serve(async () => new Response('Bad Gateway', { status: 502 }));
            await keepShell('v1');
            const open = async (path: string) =>
                (await sw.handlePage(fakeEvent(navigation(path)))).text();

            expect(await open('/dashboard')).toContain('wm-sw-shell');
            expect(await open('/cashflow')).toBe('Bad Gateway');
        });

        it('is not kept when it is of another version than its files', async () => {
            serve(offline);
            await keepShell('v9');

            await expect(
                sw.handleDocument(fakeEvent(navigation('/budgets'))),
            ).rejects.toThrow('Failed to fetch');
        });

        it('is fetched once for each version, and only with its files', async () => {
            const fetchMock = serve(offline);
            const shellRequests = () =>
                fetchMock.mock.calls.filter(([url]) => url === '/offline')
                    .length;

            await keepShell('v1');
            await keepShell('v1');
            expect(shellRequests()).toBe(1);

            await keepShell('v2');
            expect(shellRequests()).toBe(2);

            fetchMock.mockImplementation(async (url) =>
                url === '/build/manifest.json'
                    ? jsonResponse({
                          'resources/js/app.tsx': { file: 'assets/new.js' },
                      })
                    : offline(),
            );
            await keepShell('v3');
            expect(shellRequests()).toBe(2);
        });

        it('leaves the browser to say so without one', async () => {
            serve(offline);

            await expect(
                sw.handleDocument(fakeEvent(navigation('/budgets'))),
            ).rejects.toThrow('Failed to fetch');
        });
    });

    describe('handlePage', () => {
        it('stores a fresh page, then serves it from the cache with the marker', async () => {
            installFakeCaches();
            stubFetch(async () => htmlResponse('<html><head></head>v1</html>'));

            const first = fakeEvent(navigation('/dashboard'));
            expect(await (await sw.handlePage(first)).text()).toBe(
                '<html><head></head>v1</html>',
            );
            await first.settle();

            const second = fakeEvent(navigation('/dashboard'));
            const served = await sw.handlePage(second);
            expect(await served.text()).toMatch(
                /^<html><head><meta name="wm-sw-cached-at" content="\d{13}"><\/head>v1<\/html>$/,
            );
            expect(served.headers.has('x-wm-cached-at')).toBe(false);
        });

        it('serves the cached page offline', async () => {
            installFakeCaches();
            const fetchMock = stubFetch(async () =>
                htmlResponse('<html><head></head></html>'),
            );
            const first = fakeEvent(navigation('/accounts'));
            await sw.handlePage(first);
            await first.settle();

            fetchMock.mockImplementation(offline);
            const second = fakeEvent(navigation('/accounts'));
            const served = await sw.handlePage(second);
            await second.settle();

            expect(await served.text()).toContain('wm-sw-cached-at');
        });

        it('goes to the network first on a reload, falling back offline', async () => {
            installFakeCaches();
            const fetchMock = stubFetch(async () =>
                htmlResponse('<html><head></head>v1</html>'),
            );
            const first = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(first);
            await first.settle();

            fetchMock.mockImplementation(async () =>
                htmlResponse('<html><head></head>v2</html>'),
            );
            const reload = fakeEvent(navigation('/dashboard', 'no-cache'));
            expect(await (await sw.handlePage(reload)).text()).toBe(
                '<html><head></head>v2</html>',
            );

            fetchMock.mockImplementation(offline);
            const offlineReload = fakeEvent(navigation('/dashboard', 'reload'));
            expect(await (await sw.handlePage(offlineReload)).text()).toContain(
                'wm-sw-cached-at',
            );
        });

        it('hides the skeletons of the server HTML only when it has a copy of a filled view', async () => {
            installFakeCaches();
            const html =
                '<html><head></head><i class="h-4 animate-pulse"></i></html>';
            const hidden = 'class="h-4 animate-pulse wm-hidden"';
            stubFetch(async () => htmlResponse(html));
            const open = async (path: string, cache?: string) => {
                const event = fakeEvent(navigation(path, cache));
                const text = await (await sw.handlePage(event)).text();
                await event.settle();

                return text;
            };

            const store = (path: string) =>
                sw.handlePageStored({ path, version: 'v1' });

            expect(await open('/dashboard')).toBe(html);
            await store('/dashboard');
            expect(await open('/dashboard')).toContain(hidden);
            expect(await open('/dashboard', 'no-cache')).toContain(hidden);

            await open('/cashflow');
            await store('/cashflow');
            expect(await open('/cashflow')).toContain(hidden);
            // The URL cashflow rewrites itself to, on its first reload.
            expect(
                await open('/cashflow?period=2026-12', 'no-cache'),
            ).toContain(hidden);

            // Its chart asks for figures that may not be stored.
            await open('/accounts/1');
            await store('/accounts/1');
            expect(await open('/accounts/1')).not.toContain(hidden);
        });

        it('still hides them on the first entry after a write dropped the page', async () => {
            const stores = installFakeCaches();
            stubFetch(async () =>
                htmlResponse(
                    '<html><head></head><i class="animate-pulse"></i></html>',
                ),
            );
            const first = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(first);
            await first.settle();
            await sw.handlePageStored({ path: '/dashboard', version: 'v1' });
            stores.delete(sw.PAGES_CACHE);

            const next = fakeEvent(navigation('/dashboard'));
            expect(await (await sw.handlePage(next)).text()).toContain(
                'wm-hidden',
            );
        });

        it('forgets only that page when the refresh redirects', async () => {
            const stores = installFakeCaches();
            const fetchMock = stubFetch(async () =>
                htmlResponse('<html><head></head></html>'),
            );
            for (const path of ['/dashboard', '/accounts']) {
                const event = fakeEvent(navigation(path));
                await sw.handlePage(event);
                await event.settle();
            }

            fetchMock.mockImplementation(async () => loginRedirect());
            const refresh = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(refresh);
            await refresh.settle();

            expect([...stores.get(sw.PAGES_CACHE)!.keys()]).toEqual([
                `${ORIGIN}/accounts`,
            ]);
        });

        it('keeps the cached page through a server error', async () => {
            const stores = installFakeCaches();
            const fetchMock = stubFetch(async () =>
                htmlResponse('<html><head></head></html>'),
            );
            const first = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(first);
            await first.settle();

            fetchMock.mockImplementation(async () =>
                htmlResponse('down', { status: 503 }),
            );
            const refresh = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(refresh);
            await refresh.settle();

            expect(stores.get(sw.PAGES_CACHE)!.size).toBe(1);
        });

        it('purges every cached page and JSON on a 419', async () => {
            const stores = installFakeCaches();
            const fetchMock = stubFetch(async () =>
                htmlResponse('<html><head></head></html>'),
            );
            const first = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(first);
            await first.settle();

            fetchMock.mockImplementation(async () =>
                htmlResponse('expired', { status: 419 }),
            );
            const refresh = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(refresh);
            await refresh.settle();

            expect(stores.has(sw.PAGES_CACHE)).toBe(false);
            expect(stores.has(sw.DATA_CACHE)).toBe(false);
        });

        it('does not store dev server pages', async () => {
            const stores = installFakeCaches();
            stubFetch(async () =>
                htmlResponse(
                    '<html><head><script src="http://localhost:5173/@vite/client"></script></head></html>',
                ),
            );

            const event = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(event);
            await event.settle();

            expect(stores.get(sw.PAGES_CACHE)?.size ?? 0).toBe(0);
        });

        it('still answers when the cache cannot be written', async () => {
            installFakeCaches({ failWrites: true });
            stubFetch(async () => htmlResponse('<html><head></head></html>'));

            const event = fakeEvent(navigation('/dashboard'));
            const response = await sw.handlePage(event);
            await event.settle();

            expect(response.status).toBe(200);
        });
    });

    describe('precache', () => {
        const page = (name: string, imports: string[] = []) => ({
            file: `assets/${name}.js`,
            imports,
        });
        const manifest: Manifest = {
            'resources/js/app.tsx': {
                file: 'assets/app.js',
                css: ['assets/app.css'],
                imports: ['_vendor.js'],
                dynamicImports: [
                    'resources/js/pages/dashboard.tsx',
                    'resources/js/pages/settings/profile.tsx',
                ],
            },
            'resources/js/pages/dashboard.tsx': {
                ...page('dashboard', ['_chart.js']),
                dynamicImports: ['resources/js/components/lazy-card.tsx'],
            },
            'resources/js/pages/cashflow/index.tsx': page('cashflow'),
            'resources/js/pages/forecast/index.tsx': page('forecast'),
            'resources/js/pages/transactions/index.tsx': page('transactions'),
            'resources/js/pages/transactions/categorize.tsx':
                page('categorize'),
            'resources/js/pages/Accounts/Index.tsx': page('accounts'),
            'resources/js/pages/Accounts/Show.tsx': page('account'),
            'resources/js/pages/settings/profile.tsx': page('profile', [
                '_settings.js',
            ]),
            'resources/js/components/lazy-card.tsx': page('lazy-card'),
            // Chunks can import each other.
            '_chart.js': {
                ...page('chart', ['_vendor.js']),
                css: ['assets/chart.css'],
            },
            '_vendor.js': page('vendor', ['_chart.js']),
            '_settings.js': page('settings'),
        };
        const expected = [
            'account.js',
            'accounts.js',
            'app.css',
            'app.js',
            'cashflow.js',
            'chart.css',
            'chart.js',
            'dashboard.js',
            'forecast.js',
            'lazy-card.js',
            'transactions.js',
            'vendor.js',
        ].map((name) => `/build/assets/${name}`);
        const absolute = (path: string) => `${ORIGIN}${path}`;

        it('picks the main views, what they import and nothing else', () => {
            expect(sw.mainViewAssets(manifest).sort()).toEqual(expected);
        });

        it('downloads what is missing when a fresh main view arrives', async () => {
            const stores = installFakeCaches();
            stores.set(
                sw.ASSETS_CACHE,
                new Map([
                    [absolute('/build/assets/app.js'), new Response('cached')],
                ]),
            );
            const fetchMock = stubFetch(async (request) => {
                if (request === '/build/manifest.json') {
                    return jsonResponse(manifest);
                }

                if (request === '/build/assets/chart.js') {
                    return offline();
                }

                return typeof request === 'string'
                    ? new Response('asset')
                    : htmlResponse('<html><head></head></html>');
            });

            const event = fakeEvent(navigation('/dashboard'));
            await sw.handlePage(event);
            await event.settle();

            // One failed file doesn't stop the others.
            expect([...stores.get(sw.ASSETS_CACHE)!.keys()].sort()).toEqual(
                expected
                    .filter((url) => url !== '/build/assets/chart.js')
                    .map(absolute),
            );
            expect(fetchMock).not.toHaveBeenCalledWith('/build/assets/app.js');
        });

        it('matches the page files of the main views and the shell', () => {
            const pages = globSync('resources/js/pages/**/*.tsx', {
                cwd: resolve(__dirname, '../..'),
            }).filter((path) => !path.endsWith('.test.tsx'));
            const pagesManifest = Object.fromEntries(
                pages.map((path) => [path, { file: path }]),
            );

            expect(sw.mainViewAssets(pagesManifest).sort()).toEqual(
                [
                    'Accounts/Index',
                    'Accounts/Show',
                    'budgets/index',
                    'budgets/show',
                    'cashflow/index',
                    'dashboard',
                    'forecast/index',
                    'offline',
                    'savings-goals/show',
                    'transactions/index',
                ].map((name) => `/build/resources/js/pages/${name}.tsx`),
            );
        });

        it('makes room without dropping an old file the build still needs', async () => {
            const stores = installFakeCaches();
            const old = Array.from(
                { length: 999 },
                (_, i) => `/build/assets/old-${i}.js`,
            );
            stores.set(
                sw.ASSETS_CACHE,
                new Map(
                    ['/build/assets/vendor.js', ...old].map((path) => [
                        absolute(path),
                        new Response('cached'),
                    ]),
                ),
            );
            stubFetch(async (request) =>
                request === '/build/manifest.json'
                    ? jsonResponse(manifest)
                    : new Response('asset'),
            );

            await sw.precacheMainViews();

            const cached = [...stores.get(sw.ASSETS_CACHE)!.keys()];
            expect(cached).toEqual(
                expect.arrayContaining(expected.map(absolute)),
            );
            expect(cached).toHaveLength(700);
            expect(cached).not.toContain(absolute(old[0]));
            expect(cached).toContain(absolute(old[998]));
        });

        it('does nothing without a manifest', async () => {
            const stores = installFakeCaches();
            const fetchMock = stubFetch(async () =>
                htmlResponse('not found', { status: 404 }),
            );

            await sw.precacheMainViews();

            expect(fetchMock).toHaveBeenCalledTimes(1);
            expect(stores.size).toBe(0);
        });
    });

    describe('handleAsset', () => {
        it('serves a stored asset without the network', async () => {
            installFakeCaches();
            const fetchMock = stubFetch(
                async () => new Response('console.log(1)'),
            );
            const request = fakeRequest('/build/assets/app-Ab12.js', {
                destination: 'script',
            });

            const first = fakeEvent(request);
            await sw.handleAsset(first);
            await first.settle();
            fetchMock.mockImplementation(offline);

            expect(
                await (await sw.handleAsset(fakeEvent(request))).text(),
            ).toBe('console.log(1)');
        });
    });

    describe('handleData', () => {
        it.each([
            ['the network fails', offline],
            ['a proxy says it is down', async () => jsonResponse({}, 503)],
        ])('falls back to the last good JSON when %s', async (_, failure) => {
            installFakeCaches();
            const fetchMock = stubFetch(async () =>
                jsonResponse({ total: 42 }),
            );
            const request = fakeRequest('/dashboards/abc/widgets/data');

            const first = fakeEvent(request);
            await sw.handleData(first);
            await first.settle();
            fetchMock.mockImplementation(failure);

            const fallback = await sw.handleData(fakeEvent(request));
            expect(await fallback.json()).toEqual({ total: 42 });
            // How the page tells it from the server's own answer.
            expect(
                Number(fallback.headers.get('x-wm-cached-at')),
            ).toBeGreaterThan(0);
        });

        it('returns fresh JSON when the cache cannot be written', async () => {
            installFakeCaches({ failWrites: true });
            stubFetch(async () => jsonResponse({ total: 7 }));

            const event = fakeEvent(fakeRequest('/api/transactions'));
            const response = await sw.handleData(event);
            await event.settle();

            expect(await response.json()).toEqual({ total: 7 });
        });

        it('does not store non-JSON or failed responses', async () => {
            const stores = installFakeCaches();
            stubFetch(async () =>
                htmlResponse('<html></html>', { status: 500 }),
            );

            const event = fakeEvent(fakeRequest('/api/transactions'));
            await sw.handleData(event);
            await event.settle();

            expect(stores.get(sw.DATA_CACHE)?.size ?? 0).toBe(0);
        });

        it('purges cached data on a 401', async () => {
            const stores = installFakeCaches();
            stores.set(sw.DATA_CACHE, new Map([['x', jsonResponse({})]]));
            stubFetch(async () =>
                jsonResponse({ message: 'Unauthenticated.' }, 401),
            );

            const event = fakeEvent(fakeRequest('/api/transactions'));
            await sw.handleData(event);
            await event.settle();

            expect(stores.has(sw.DATA_CACHE)).toBe(false);
        });

        it('only gives an answer from before a save when offline', async () => {
            installFakeCaches();
            const fetchMock = stubFetch(async () => jsonResponse({ a: 1 }));
            const first = fakeEvent(fakeRequest('/api/balances'));
            await sw.handleData(first);
            await first.settle();
            await sw.invalidateCaches('pages');
            fetchMock.mockImplementation(offline);

            vi.stubGlobal('self', { navigator: { onLine: true } });
            await expect(
                sw.handleData(fakeEvent(fakeRequest('/api/balances'))),
            ).rejects.toThrow('Failed to fetch');

            vi.stubGlobal('self', { navigator: { onLine: false } });
            const served = await sw.handleData(
                fakeEvent(fakeRequest('/api/balances')),
            );
            expect(await served.json()).toEqual({ a: 1 });
        });

        it('fails offline when nothing was cached', async () => {
            installFakeCaches();
            stubFetch(offline);

            await expect(
                sw.handleData(fakeEvent(fakeRequest('/api/transactions'))),
            ).rejects.toThrow('Failed to fetch');
        });
    });
});
