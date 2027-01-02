import {
    config,
    createAccount,
    createBankingConnection,
    createUser,
    dontSee,
    enableBanking,
    expect,
    loginAs,
    now,
    type Page,
    requestsSettled,
    type Row,
    see,
    stubHttp,
    test,
    travelTo,
} from '../support';

/** Coming back to an app that stayed open, or that opened offline, syncs the banks as opening it does. */

const STATUS = '**/open-banking/app-open-sync/status*';

/** A user whose bank has just synced: opening the app finds nothing to ask it. */
async function seed(): Promise<Row> {
    await config({ 'subscriptions.enabled': false });
    await stubHttp([
        {
            url: 'api.enablebanking.com/accounts/*/transactions*',
            json: {
                transactions: [
                    {
                        transaction_id: 'tx-1',
                        status: 'BOOK',
                        credit_debit_indicator: 'DBIT',
                        transaction_amount: {
                            amount: '12.50',
                            currency: 'EUR',
                        },
                        booking_date: now().toDateString(),
                        remittance_information: ['Bakery while away'],
                    },
                ],
                continuation_key: null,
            },
        },
    ]);
    await enableBanking.fake();

    const user = await createUser({ email_verified_at: now() }, 'onboarded');
    const connection = await createBankingConnection({
        user_id: user.id,
        aspsp_name: 'BBVA',
    });
    await createAccount({
        user_id: user.id,
        banking_connection_id: connection.id,
        external_account_id: 'ext-1',
        name: 'Everyday',
        type: 'checking',
        currency_code: 'EUR',
    });

    return user;
}

const chip = (page: Page) => page.locator('[data-testid=app-open-sync-chip]');

/** How many times the page has asked for the round. */
function countAsks(page: Page): () => number {
    let asks = 0;
    page.on('request', (request) => {
        if (request.url().includes('/app-open-sync/status')) {
            asks += 1;
        }
    });

    return () => asks;
}

async function setHidden(page: Page, hidden: boolean): Promise<void> {
    await page.evaluate((isHidden) => {
        Object.defineProperty(document, 'visibilityState', {
            configurable: true,
            get: () => (isHidden ? 'hidden' : 'visible'),
        });
        document.dispatchEvent(new Event('visibilitychange'));
    }, hidden);
}

test('syncs again on coming back after a while, and not after a few seconds', async ({
    page,
}) => {
    await page.clock.install();
    await loginAs(page, await seed());
    const asks = countAsks(page);
    await page.goto('/transactions');
    await expect(chip(page)).toBeVisible();
    await requestsSettled();
    expect(asks()).toBe(1);

    // Past the server's cooldown and the 15 minutes a sync stays recent.
    await travelTo(now().addHour());
    await setHidden(page, true);
    await page.clock.fastForward('00:10');
    await setHidden(page, false);
    await page.clock.fastForward('00:10');
    await requestsSettled();
    expect(asks()).toBe(1);
    await dontSee(page, 'Bakery while away');

    await setHidden(page, true);
    await page.clock.fastForward('40:00');
    expect(asks()).toBe(1);

    const answer = page.waitForResponse(STATUS);
    await setHidden(page, false);
    await answer;
    await page.clock.fastForward('00:03');
    await expect(chip(page)).toContainText('1 new');
    await see(page, 'Bakery while away');
});

test.describe('opened offline', () => {
    // What the page asks for and cannot reach is the point here.
    test.use({ failOnPageErrors: false });

    test('waits for the connection, and then syncs', async ({ page }) => {
        await loginAs(page, await seed());
        await page.goto('/transactions');
        await expect(chip(page)).toBeVisible();
        await page.evaluate(() => navigator.serviceWorker.ready);
        await requestsSettled();
        // The worker keeps the shell after it takes charge.
        await expect
            .poll(() =>
                page.evaluate(async () =>
                    (await caches.keys()).some((name) =>
                        name.startsWith('wm-shell'),
                    ),
                ),
            )
            .toBe(true);
        await page.waitForTimeout(1_000);

        const context = page.context();
        await context.setOffline(true);
        const reopened = await context.newPage();
        const asks = countAsks(reopened);
        await page.close();
        await reopened.goto('/transactions');
        await expect(
            reopened.locator('[data-testid=offline-banner]'),
        ).toBeVisible();
        await travelTo(now().addHour());
        await reopened.waitForTimeout(5_000);
        expect(asks()).toBe(0);

        await context.setOffline(false);
        await expect(chip(reopened)).toContainText('1 new');
        await see(reopened, 'Bakery while away');
    });
});
