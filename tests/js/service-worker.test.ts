import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const ORIGIN = 'https://app.test';

type Route = 'asset' | 'page' | 'data' | null;

interface ServiceWorkerModule {
    routeRequest: (request: Request | FakeRequest, origin: string) => Route;
    insertCachedAtMarker: (html: string, cachedAt: number) => string;
    isStorablePage: (response: Response) => boolean;
    isStorableData: (response: Response) => boolean;
    handlePage: (event: {
        request: FakeRequest;
        waitUntil: (promise: Promise<unknown>) => void;
    }) => Promise<Response>;
    handleData: (request: FakeRequest) => Promise<Response>;
    CURRENT_CACHES: string[];
}

interface FakeRequest {
    method: string;
    url: string;
    mode: string;
    destination: string;
    headers: Headers;
}

/** Evaluates public/sw.js as plain script and hands back its functions. */
function loadServiceWorker(): ServiceWorkerModule {
    const source = readFileSync(
        resolve(__dirname, '../../public/sw.js'),
        'utf8',
    );

    return new Function(
        `${source}\nreturn { routeRequest, insertCachedAtMarker, isStorablePage, isStorableData, handlePage, handleData, CURRENT_CACHES };`,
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
        ...overrides,
        url: path.startsWith('http') ? path : `${ORIGIN}${path}`,
        headers: new Headers(overrides.headers ?? {}),
    };
}

function navigation(path: string): FakeRequest {
    return fakeRequest(path, { mode: 'navigate', destination: 'document' });
}

function htmlResponse(body: string, init: ResponseInit = {}): Response {
    return new Response(body, {
        status: 200,
        headers: { 'Content-Type': 'text/html; charset=UTF-8' },
        ...init,
    });
}

/** A Cache API stand-in keyed on the URL, enough for the worker's calls. */
function installFakeCaches(): Map<string, Map<string, Response>> {
    const stores = new Map<string, Map<string, Response>>();
    const keyOf = (request: string | FakeRequest) =>
        typeof request === 'string' ? request : request.url;
    const open = (name: string) => {
        if (!stores.has(name)) {
            stores.set(name, new Map());
        }

        const store = stores.get(name)!;

        return {
            match: async (request: string | FakeRequest) =>
                store.get(keyOf(request))?.clone(),
            put: async (request: string | FakeRequest, response: Response) => {
                store.set(keyOf(request), response);
            },
            delete: async (request: string | FakeRequest) =>
                store.delete(keyOf(request)),
            keys: async () => [...store.keys()].map((url) => ({ url })),
        };
    };

    vi.stubGlobal('caches', {
        open: async (name: string) => open(name),
        match: async (
            request: FakeRequest,
            { cacheName }: { cacheName: string },
        ) => open(cacheName).match(request),
    });

    return stores;
}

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
        ])('leaves the navigation to %s to the network', (path) => {
            expect(sw.routeRequest(navigation(path), ORIGIN)).toBeNull();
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
            sw.insertCachedAtMarker(
                '<html><head lang="es"><title>x</title></head></html>',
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

    it('names every cache wm-*', () => {
        expect(sw.CURRENT_CACHES.every((name) => name.startsWith('wm-'))).toBe(
            true,
        );
    });

    describe('handlePage', () => {
        it('stores a fresh page, then serves it from the cache with the marker', async () => {
            installFakeCaches();
            vi.stubGlobal(
                'fetch',
                vi.fn(async () => htmlResponse('<html><head></head>v1</html>')),
            );
            const waitUntil = vi.fn();

            const first = await sw.handlePage({
                request: navigation('/dashboard'),
                waitUntil,
            });
            expect(await first.text()).toBe('<html><head></head>v1</html>');

            const second = await sw.handlePage({
                request: navigation('/dashboard'),
                waitUntil,
            });
            expect(await second.text()).toMatch(
                /^<html><head><meta name="wm-sw-cached-at" content="\d+"><\/head>v1<\/html>$/,
            );
            expect(second.headers.has('x-wm-cached-at')).toBe(false);
            expect(waitUntil).toHaveBeenCalledOnce();
        });

        it('forgets the cached page when the refresh redirects to the login', async () => {
            const stores = installFakeCaches();
            const fetchMock = vi.fn(async () =>
                htmlResponse('<html><head></head></html>'),
            );
            vi.stubGlobal('fetch', fetchMock);
            await sw.handlePage({
                request: navigation('/dashboard'),
                waitUntil: () => {},
            });

            const redirect = new Response(null, { status: 200 });
            Object.defineProperty(redirect, 'type', {
                value: 'opaqueredirect',
            });
            Object.defineProperty(redirect, 'status', { value: 0 });
            fetchMock.mockResolvedValueOnce(redirect);
            const refreshes: Promise<unknown>[] = [];
            await sw.handlePage({
                request: navigation('/dashboard'),
                waitUntil: (promise) => refreshes.push(promise),
            });
            await Promise.all(refreshes);

            expect([...stores.get('wm-pages-v2')!.keys()]).toEqual([]);
        });

        it('does not store dev server pages', async () => {
            const stores = installFakeCaches();
            vi.stubGlobal(
                'fetch',
                vi.fn(async () =>
                    htmlResponse(
                        '<html><head><script src="http://localhost:5173/@vite/client"></script></head></html>',
                    ),
                ),
            );

            await sw.handlePage({
                request: navigation('/dashboard'),
                waitUntil: () => {},
            });

            expect(stores.get('wm-pages-v2')!.size).toBe(0);
        });
    });

    describe('handleData', () => {
        it('falls back to the last good JSON when the network fails', async () => {
            installFakeCaches();
            const fetchMock = vi.fn(
                async () =>
                    new Response('{"total":42}', {
                        headers: { 'Content-Type': 'application/json' },
                    }),
            );
            vi.stubGlobal('fetch', fetchMock);
            const request = fakeRequest('/dashboards/abc/widgets/data');

            await sw.handleData(request);
            fetchMock.mockRejectedValueOnce(new TypeError('Failed to fetch'));

            expect(await (await sw.handleData(request)).json()).toEqual({
                total: 42,
            });
        });

        it('does not store non-JSON or failed responses', async () => {
            const stores = installFakeCaches();
            vi.stubGlobal(
                'fetch',
                vi.fn(async () =>
                    htmlResponse('<html></html>', { status: 500 }),
                ),
            );

            await sw.handleData(fakeRequest('/api/transactions'));

            expect(stores.get('wm-data-v2')?.size ?? 0).toBe(0);
        });

        it('fails offline when nothing was cached', async () => {
            installFakeCaches();
            vi.stubGlobal(
                'fetch',
                vi.fn(async () => {
                    throw new TypeError('Failed to fetch');
                }),
            );

            await expect(
                sw.handleData(fakeRequest('/api/transactions')),
            ).rejects.toThrow('Failed to fetch');
        });
    });
});
