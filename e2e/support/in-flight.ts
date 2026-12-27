import type { Page, Request } from '@playwright/test';

const SETTLE_TIMEOUT_MS = 5_000;

const writes = new Set<Request>();

/** Follows the page's writes: many screens move on before the server has answered. */
export function trackWrites(page: Page): void {
    page.on('request', (request) => {
        if (request.method() !== 'GET') {
            writes.add(request);
        }
    });
    page.on('requestfinished', (request) => writes.delete(request));
    page.on('requestfailed', (request) => writes.delete(request));
}

export function forgetWrites(): void {
    writes.clear();
}

/** Waits for the writes in flight, so a test never reads the database halfway through one. */
export async function writesSettled(): Promise<void> {
    const deadline = Date.now() + SETTLE_TIMEOUT_MS;

    while (writes.size > 0) {
        if (Date.now() > deadline) {
            const pending = [...writes].map((request) => request.url());

            throw new Error(`Still waiting for ${pending.join(', ')}`);
        }

        await new Promise((done) => setTimeout(done, 20));
    }
}
