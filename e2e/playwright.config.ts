import { defineConfig } from '@playwright/test';

export default defineConfig({
    testDir: './specs',
    globalSetup: './support/global-setup.ts',
    outputDir: './test-results',
    fullyParallel: true,
    forbidOnly: Boolean(process.env.CI),
    retries: process.env.CI ? 1 : 0,
    // Each worker runs a server and a browser of its own.
    workers: Number(process.env.E2E_WORKERS ?? (process.env.CI ? 2 : 4)),
    timeout: 60_000,
    expect: { timeout: 15_000 },
    reporter: process.env.CI
        ? [['github'], ['list'], ['html', { open: 'never' }]]
        : [['list']],
    use: {
        headless: true,
        // The page never reaches the internet either: Sentry, PostHog, a bank's logo.
        launchOptions: {
            args: ['--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'],
        },
        testIdAttribute: 'data-test',
        actionTimeout: 15_000,
        navigationTimeout: 30_000,
        locale: 'en-US',
        timezoneId: 'UTC',
        colorScheme: 'light',
        viewport: { width: 1728, height: 1117 },
        screenshot: 'only-on-failure',
        trace: 'retain-on-failure',
    },
});
