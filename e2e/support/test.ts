import { test as base, expect } from '@playwright/test';
import {
    config,
    fakeCurrencyApi,
    forgetHttpStubs,
    reset,
    useServer,
} from './app';
import { truncate } from './database';
import { resetFactories } from './factories';
import { forgetRequests, trackRequests } from './in-flight';
import { type Server, startServer } from './server';

type TestFixtures = {
    /** Leaves the server as new for each test. */
    cleanServer: void;
    /** Fails the test on a JavaScript error nobody caught. Turn it off where one is expected. */
    failOnPageErrors: boolean;
};

type WorkerFixtures = { server: Server };

export const test = base.extend<TestFixtures, WorkerFixtures>({
    server: [
        // Playwright reads the fixtures a function needs from its destructured argument.
        // eslint-disable-next-line no-empty-pattern
        async ({}, provide, workerInfo) => {
            const server = await startServer(
                workerInfo.parallelIndex,
                workerInfo.workerIndex,
            );
            useServer(server.url);
            await provide(server);
            await server.stop();
        },
        { scope: 'worker', timeout: 120_000 },
    ],

    baseURL: async ({ server }, provide) => provide(server.url),

    cleanServer: [
        async ({ server }, provide) => {
            useServer(server.url);
            forgetHttpStubs();
            resetFactories();
            await reset();
            // First of all: until there are stubs, the reset leaves outbound HTTP real.
            await fakeCurrencyApi();
            await truncate();
            // The paywall has tests of its own, which turn it on.
            await config({ 'subscriptions.enabled': false });
            await provide();
        },
        { auto: true },
    ],

    failOnPageErrors: [true, { option: true }],

    page: async ({ page, failOnPageErrors }, provide) => {
        trackRequests(page);

        const errors: Error[] = [];
        page.on('pageerror', (error) => errors.push(error));

        await provide(page);
        forgetRequests();

        if (failOnPageErrors) {
            expect(errors, 'JavaScript errors on the page').toEqual([]);
        }
    },
});

export { expect };
