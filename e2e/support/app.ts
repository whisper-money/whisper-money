import type { BrowserContext, Page } from '@playwright/test';
import type { Row } from './database';
import { freeze, type Moment } from './dates';

/** The server under test, set once per worker by the `server` fixture. */
export let url = '';

export function useServer(serverUrl: string): void {
    url = serverUrl;
}

/** Calls one of the server's `/_test/*` hooks: see "Test hooks" in `rust/README.md`. */
export async function hook<T = unknown>(
    path: string,
    body?: unknown,
    method: 'GET' | 'POST' = 'POST',
): Promise<T> {
    const response = await fetch(`${url}/_test/${path}`, {
        method,
        headers: {
            Accept: 'application/json',
            'Content-Type': 'application/json',
        },
        body: method === 'POST' ? JSON.stringify(body ?? {}) : undefined,
    });

    if (!response.ok) {
        throw new Error(
            `/_test/${path} answered ${response.status}: ${(await response.text()).slice(0, 2000)}`,
        );
    }

    return response.json() as Promise<T>;
}

/** A request to the app itself, outside the browser. */
export function request(path: string, init: RequestInit): Promise<Response> {
    return fetch(`${url}${path}`, init);
}

/** Logs the browser in as the user, without going through the form. */
export async function loginAs(page: Page, user: Row): Promise<void> {
    await contextHook(page.context(), 'login-as', { user_id: user.id });
}

/** Puts these keys in the browser's session; a `null` takes the key out. */
export async function putInSession(
    page: Page,
    values: Record<string, unknown>,
): Promise<void> {
    await contextHook(page.context(), 'session', values);
}

async function contextHook(
    context: BrowserContext,
    path: string,
    data: unknown,
): Promise<void> {
    const response = await context.request.post(`${url}/_test/${path}`, {
        data,
        headers: { Accept: 'application/json' },
    });

    if (!response.ok()) {
        throw new Error(
            `/_test/${path} answered ${response.status()}: ${await response.text()}`,
        );
    }
}

/** Overrides settings for the rest of the test. */
export async function config(values: Record<string, unknown>): Promise<void> {
    const { ignored } = await hook<{ ignored: string[] }>('config', values);

    if (ignored.length > 0) {
        throw new Error(`The server doesn't read ${ignored.join(', ')}`);
    }
}

/** Stops the application's clock. The browser's keeps running. */
export async function travelTo(moment: Moment): Promise<void> {
    await hook('clock', { now: moment.toISOString() });
    freeze(moment);
}

export async function reset(): Promise<void> {
    await hook('reset');
    freeze(null);
}

type Kind = 'mail' | 'notifications' | 'jobs' | 'events';

/** Records what the application sends of these kinds, instead of sending it. */
export async function fake(...kinds: Kind[]): Promise<void> {
    await hook('fake', { kinds });
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
export async function captured(kind: Kind): Promise<any> {
    return hook(`captured/${kind}`, undefined, 'GET');
}

export type HttpStub = { url: string; status?: number; json?: unknown };

let currentStubs: HttpStub[] = [];

/**
 * Answers the application's outbound HTTP with these stubs, matched in order, after the ones
 * already there. What no stub matches gets an empty 200: nothing reaches the network.
 */
export async function stubHttp(stubs: HttpStub[]): Promise<void> {
    currentStubs = [...currentStubs, ...stubs];

    await hook('http-stubs', {
        stubs: currentStubs.map(({ url, status = 200, json = {} }) => ({
            url,
            responses: [
                {
                    status,
                    body: JSON.stringify(json),
                    headers: { 'Content-Type': 'application/json' },
                },
            ],
        })),
    });
}

export function forgetHttpStubs(): void {
    currentStubs = [];
}

export type RecordedRequest = { method: string; url: string; body: string };

export function httpRequests(): Promise<RecordedRequest[]> {
    return hook('http-requests', undefined, 'GET');
}

/** The currencies the app offers: `config/currencies.php`, `rust/src/currencies.rs`. */
const CURRENCIES =
    'usd eur gbp jpy chf czk cad aud nzd cny inr pkr mxn ars bob clp pyg pen uyu ves brl cop dop sar kwd btc rsd ngn ghs sek gtq hnl hkd thb dkk sgd'.split(
        ' ',
    );

/** Every exchange rate at 1:1, so no page waits for the public rates CDN. */
export async function fakeCurrencyApi(): Promise<void> {
    const rates = { usd: 1, eur: 1, gbp: 1, jpy: 1, btc: 1, eth: 1 };

    await stubHttp(
        CURRENCIES.map((currency) => ({
            url: `*/currencies/${currency}.min.json`,
            json: { date: '2024-01-01', [currency]: rates },
        })),
    );
}
