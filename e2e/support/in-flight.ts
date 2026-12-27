import type { Page, Request } from '@playwright/test';

const SETTLE_TIMEOUT_MS = 5_000;
const QUIET_MS = 300;

const requests = new Set<Request>();

/** Follows the page's requests: many screens move on before the server has answered. */
export function trackRequests(page: Page): void {
    page.on('request', (request) => requests.add(request));
    page.on('requestfinished', (request) => requests.delete(request));
    page.on('requestfailed', (request) => requests.delete(request));
}

export function forgetRequests(): void {
    requests.clear();
}

/** Waits for the writes in flight, so a test never reads the database halfway through one. */
export async function writesSettled(): Promise<void> {
    await settled((request) => request.method() !== 'GET', 0);
}

/**
 * Waits until the page stops asking for things. Each request writes the whole session back, so one
 * still running while the test goes to a page that redirects can undo the redirect's `url.intended`.
 */
export async function requestsSettled(): Promise<void> {
    await settled(() => true, QUIET_MS);
}

async function settled(
    matters: (request: Request) => boolean,
    quietMs: number,
): Promise<void> {
    const deadline = Date.now() + SETTLE_TIMEOUT_MS;
    let quietSince = Date.now();

    for (;;) {
        const pending = [...requests].filter(matters);

        if (pending.length > 0) {
            quietSince = Date.now();
        } else if (Date.now() - quietSince >= quietMs) {
            return;
        }

        if (Date.now() > deadline) {
            throw new Error(
                `Still waiting for ${pending.map((request) => request.url()).join(', ')}`,
            );
        }

        await new Promise((done) => setTimeout(done, 20));
    }
}
