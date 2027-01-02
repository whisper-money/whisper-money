import {
    auth,
    config,
    createAccount,
    createAccountBalance,
    createBank,
    createBudget,
    createBudgetPeriod,
    createCategory,
    createSavingsGoal,
    createTransaction,
    createUser,
    dontSee,
    expect,
    fakeCurrencyApi,
    forCategories,
    iPhone15,
    loginAs,
    now,
    type Page,
    requestsSettled,
    row,
    type Row,
    see,
    setFeature,
    test,
    updateWhere,
} from '../support';
import type { Server } from '../support/server';

/**
 * Opening the app with no connection after it was fully closed: a new page with
 * the storage of the one before, answered by the real service worker.
 */

/** One view and a text that only its data can put on screen. */
interface View {
    path: string;
    shows: string;
}

async function seed(
    attributes: Row = {},
): Promise<{ user: Row; views: View[] }> {
    const user = await auth.user({ currency_code: 'USD', ...attributes });
    await setFeature('Forecast', user, true);

    const bank = await createBank({ name: 'Offline Bank' });
    const account = await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        name: 'Everyday Checking',
        type: 'checking',
        currency_code: 'USD',
    });

    for (const [daysAgo, balance] of [
        [60, 200000],
        [0, 250000],
    ]) {
        await createAccountBalance({
            account_id: account.id,
            balance_date: now().subDays(daysAgo).toDateString(),
            balance,
        });
    }

    const groceries = await createCategory({
        user_id: user.id,
        name: 'Groceries',
        type: 'expense',
    });
    await createTransaction({
        user_id: user.id,
        account_id: account.id,
        category_id: groceries.id,
        description: 'Corner shop',
        amount: -42000,
        currency_code: 'USD',
        transaction_date: now().toDateString(),
    });

    const budget = await createBudget(
        { user_id: user.id, name: 'Food limit' },
        forCategories(groceries),
    );
    await createBudgetPeriod({
        budget_id: budget.id,
        allocated_amount: 60000,
    });
    const goal = await createSavingsGoal({
        user_id: user.id,
        name: 'Japan trip',
    });

    return {
        user,
        views: [
            { path: '/dashboard', shows: '$2,500.00' },
            { path: '/cashflow', shows: 'Groceries' },
            { path: '/forecast', shows: '$2,500' },
            { path: '/transactions', shows: 'Corner shop' },
            { path: '/accounts', shows: 'Everyday Checking' },
            { path: `/accounts/${account.id}`, shows: '$2,500.00' },
            { path: '/budgets', shows: 'Food limit' },
            { path: `/budgets/${budget.id}`, shows: 'Groceries' },
            { path: `/savings-goals/${goal.id}`, shows: 'Link transactions' },
        ],
    };
}

async function clickLink(page: Page, path: string): Promise<void> {
    await page
        .locator(`a[href$="${path}"]`)
        .filter({ visible: true })
        .first()
        .click();
}

/** As a click on a link: an Inertia visit, never a document. */
async function visit(page: Page, { path, shows }: View): Promise<void> {
    // An account is only linked from the list of them.
    if (path.startsWith('/accounts/')) {
        await visit(page, { path: '/accounts', shows: 'Everyday Checking' });
    }

    if (/^\/(budgets|savings-goals)\//.test(path)) {
        await visit(page, { path: '/budgets', shows: 'Food limit' });
    }

    await clickLink(page, path);
    await expect.poll(() => new URL(page.url()).pathname).toBe(path);
    await see(page, shows);
    await requestsSettled();
}

async function visitAll(page: Page, views: View[]): Promise<void> {
    for (const view of views) {
        await visit(page, view);
    }
}

/** The worker is in charge, and has all it needs to open the app on its own. */
async function readyForOffline(page: Page): Promise<void> {
    await page.evaluate(() => navigator.serviceWorker.ready);
    await requestsSettled();
    await expect
        .poll(
            () =>
                page.evaluate(async () => {
                    const names = await caches.keys();

                    return names.some((name) => name.startsWith('wm-shell'));
                }),
            { timeout: 10_000 },
        )
        .toBe(true)
        // Nothing to wait for before there was a shell: the test then says why.
        .catch(() => {});
    await page.waitForTimeout(1_000);
}

/** Closes the app and opens it again at `path`. */
async function coldStart(page: Page, path: string): Promise<Page> {
    const reopened = await page.context().newPage();
    await page.close();
    await reopened.goto(path);

    return reopened;
}

async function opensOffline(page: Page, views: View[]): Promise<Page> {
    await readyForOffline(page);
    await page.context().setOffline(true);

    let current = page;

    for (const { path, shows } of views) {
        current = await coldStart(current, path);
        await see(current, shows);
        await expect(
            current.locator('[data-testid=offline-banner]'),
        ).toBeVisible();
    }

    return current;
}

// What the page asks for and cannot reach is the point here.
test.use({ failOnPageErrors: false });

test('opens every main view offline after a save', async ({ page }) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await readyForOffline(page);
    await visitAll(page, views.slice(1));

    await page.goto('/settings/account');
    await page.locator('[name="name"]').fill('Renamed Reader');
    await page.locator('[name="name"]').press('Enter');
    await requestsSettled();

    await opensOffline(page, views);
});

test('opens every main view offline after signing in, with no document loaded since', async ({
    page,
}) => {
    const { user, views } = await seed();
    await auth.signInAndOpenDashboard(page, user);
    await see(page, views[0].shows);
    await visitAll(page, views.slice(1));

    await opensOffline(page, views);
});

test('opens every main view offline after a deploy the device has loaded once', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await readyForOffline(page);
    await visitAll(page, views.slice(1));

    try {
        await deploy(server);
        const loads: string[] = [];
        const reopened = await page.context().newPage();
        await page.close();
        reopened.on('domcontentloaded', () => loads.push(reopened.url()));
        await reopened.goto('/dashboard');
        await see(reopened, views[0].shows);
        await reopened.waitForTimeout(3_000);

        // The cached page, then the new version's.
        expect(loads.length).toBeLessThanOrEqual(2);
        await opensOffline(reopened, views);
    } finally {
        await server.restart();
    }
});

/** Another version of the frontend, as the server tells it: telemetry is part of it. */
async function deploy(server: Server): Promise<void> {
    await server.restart({ TELEMETRY_ENABLED: 'false' });
    await fakeCurrencyApi();
    await config({ 'subscriptions.enabled': false });
}

test('opens every main view offline with the document of only one of them', async ({
    page,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/accounts');
    await see(page, 'Everyday Checking');
    await readyForOffline(page);
    await visitAll(
        page,
        views.filter(({ path }) => path !== '/accounts'),
    );

    await opensOffline(page, views);
});

test('opens a main view from the device when the network does not answer', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await auth.signInAndOpenDashboard(page, user);
    await see(page, views[0].shows);
    await visitAll(page, views.slice(1));
    await readyForOffline(page);

    server.hang();

    try {
        let current = page;

        for (const { path, shows } of views) {
            const startedAt = Date.now();
            current = await coldStart(current, path);
            await see(current, shows);
            expect(Date.now() - startedAt).toBeLessThan(6_000);
        }

        server.resume();
        await expect(
            current.locator('[data-testid=updating-notice]'),
        ).toHaveCount(0);
        await see(current, views.at(-1)!.shows);
    } finally {
        server.resume();
    }
});

test('says so offline where there is no copy, and leads to the views that have one', async ({
    page,
}) => {
    const { user, views } = await seed({ locale: 'es' });
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, { ...views[3] });
    await readyForOffline(page);
    await page.context().setOffline(true);

    let current = page;

    for (const path of ['/accounts', '/budgets/unknown', '/settings/account']) {
        current = await coldStart(current, path);
        await see(current, 'Esta pantalla necesita conexión');
    }

    const copies = current
        .locator('[data-testid=offline-copies]')
        .getByRole('link');
    await expect(copies).toHaveCount(2);
    await copies.filter({ hasText: 'Movimientos' }).click();
    await see(current, 'Corner shop');
});

test('does not open a form that sends everything back on the copy of a goal', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[8]);
    await clickLink(page, '/budgets');
    await see(page, 'Food limit');
    await requestsSettled();
    const link = page.getByRole('button', { name: 'Link transactions' });
    server.hang();

    try {
        await clickLink(page, views[8].path);
        await expect(link).toBeDisabled();
    } finally {
        server.resume();
    }

    await expect(link).toBeEnabled();
});

test('leads from the menu to the views that have a copy when offline', async ({
    page,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[6]);
    await readyForOffline(page);
    await page.context().setOffline(true);

    await expect(page.getByRole('button', { name: 'Create' })).toBeDisabled();
    await clickLink(page, '/accounts');
    await see(page, 'This screen needs a connection');
    await expect(
        page.locator('[data-testid=offline-copies]').getByRole('link'),
    ).toHaveText(['Dashboard', 'Budgets']);
    await expect(page.locator('[data-sonner-toast]')).toHaveCount(0);

    await page.goBack();
    await see(page, 'Food limit');
    await clickLink(page, '/accounts');
    await see(page, 'This screen needs a connection');

    await page.context().setOffline(false);
    await see(page, 'Everyday Checking');
    expect(new URL(page.url()).pathname).toBe('/accounts');
});

test('draws the budgets from the copy while online, but never one from before an edit', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[6]);
    await visit(page, views[7]);
    await updateWhere(
        'budgets',
        { user_id: user.id },
        { name: 'Renamed elsewhere' },
    );
    server.hang();

    try {
        await clickLink(page, '/budgets');
        await see(page, 'Food limit');
        await markMounted(page, 'main h1');
    } finally {
        server.resume();
    }

    await see(page, 'Renamed elsewhere');
    await expect(page.locator('main h1[data-mounted]')).toBeVisible();
    await requestsSettled();

    await clickLink(page, views[7].path);
    await expect.poll(() => new URL(page.url()).pathname).toBe(views[7].path);
    await see(page, 'Renamed elsewhere');
    await requestsSettled();
    await page.getByRole('button', { name: 'More options' }).click();
    await page.getByRole('menuitem', { name: 'Edit budget' }).click();
    await page
        .getByRole('dialog')
        .getByLabel('Budget Name')
        .fill('Renamed here');
    await page
        .getByRole('dialog')
        .getByRole('button', { name: 'Save' })
        .click();
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await see(page, 'Renamed here');
    await requestsSettled();
    server.hang();

    try {
        await clickLink(page, '/budgets');
        await page.waitForTimeout(1_500);
        await dontSee(page, 'Renamed elsewhere');
    } finally {
        server.resume();
    }

    await expect.poll(() => new URL(page.url()).pathname).toBe('/budgets');
    await see(page, 'Renamed here');
});

test('opens an account offline the day after, with the balances of the last one', async ({
    page,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[5]);
    await readyForOffline(page);
    await page.context().setOffline(true);

    const reopened = await page.context().newPage();
    await page.close();
    await reopened.clock.setFixedTime(now().addDays(1).toISOString());
    await reopened.goto(views[5].path);
    await see(reopened, views[5].shows);
});

test('opens a view under a filter nobody kept as the copy there is, until the server answers', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[3]);
    await readyForOffline(page);
    await page.context().setOffline(true);

    const reopened = await coldStart(page, '/transactions?search=nothing');
    await see(reopened, 'Corner shop');
    await expect(reopened.getByText(/data from/)).toBeVisible();
    await expect.poll(() => new URL(reopened.url()).search).toBe('');

    await reopened.context().setOffline(false);
    server.hang();

    try {
        const slow = await coldStart(reopened, '/transactions?search=nothing');
        await see(slow, 'Corner shop');
        server.resume();
        await expect(slow.getByText('Corner shop')).toHaveCount(0);
        expect(new URL(slow.url()).search).toBe('?search=nothing');
    } finally {
        server.resume();
    }
});

test('ends on the filter asked for when the connection comes back to the copy of another', async ({
    page,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[3]);
    await readyForOffline(page);
    await page.context().setOffline(true);

    const reopened = await coldStart(page, '/transactions?search=nothing');
    await see(reopened, 'Corner shop');
    await expect(reopened.getByText(/data from/)).toBeVisible();

    await reopened.context().setOffline(false);
    await expect(reopened.getByText('Corner shop')).toHaveCount(0);
    expect(new URL(reopened.url()).search).toBe('?search=nothing');
});

/** Marks an element, to tell later whether the page is still the same one. */
async function markMounted(page: Page, selector: string): Promise<void> {
    await page
        .locator(selector)
        .first()
        .evaluate((element) => element.setAttribute('data-mounted', ''));
}

const notice = '[data-testid=updating-notice]';
const bulkBar = '[data-test=bulk-actions-bar]';

test('draws the transactions from the copy while online, and then the fresh rows in place', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[3]);
    await visit(page, views[0]);

    // On another device, meanwhile.
    const shop = await row('transactions', { description: 'Corner shop' });
    await updateWhere(
        'transactions',
        { id: shop.id },
        { description: 'Corner shop, renamed' },
    );
    await createTransaction({
        user_id: user.id,
        account_id: shop.account_id,
        description: 'Bakery',
        amount: -300,
        currency_code: 'USD',
        transaction_date: now().toDateString(),
    });
    server.hang();

    try {
        await clickLink(page, '/transactions');
        await expect(
            page.getByText('Corner shop', { exact: true }).first(),
        ).toBeVisible();
        await expect(page.locator(notice)).toBeVisible();
        await page.locator('[aria-label="Select row"]').first().click();
        await markMounted(page, 'h1');
    } finally {
        server.resume();
    }

    await see(page, 'Corner shop, renamed');
    await see(page, 'Bakery');
    await expect(page.locator(notice)).toHaveCount(0);
    await expect(page.locator('h1[data-mounted]')).toHaveCount(1);
    await expect(
        page.locator('tr:has-text("Corner shop, renamed") [role="checkbox"]'),
    ).toHaveAttribute('data-state', 'checked');
});

for (const [size, viewport] of Object.entries({
    desktop: {},
    phone: iPhone15,
})) {
    test.describe(`on a ${size}`, () => {
        test.use(viewport);

        test('keeps the row being read in place when fresh ones land above it', async ({
            page,
            server,
        }) => {
            const { user, views } = await seed();
            const shop = await row('transactions', {
                description: 'Corner shop',
            });
            const add = (description: string, daysAgo: number) =>
                createTransaction({
                    user_id: user.id,
                    account_id: shop.account_id,
                    description,
                    amount: -300,
                    currency_code: 'USD',
                    transaction_date: now().subDays(daysAgo).toDateString(),
                });

            for (let number = 1; number <= 40; number++) {
                await add(`Older ${number}`, number);
            }

            await loginAs(page, user);
            await page.goto('/dashboard');
            await see(page, views[0].shows);
            await visit(page, views[3]);
            await visit(page, views[0]);

            for (const number of Array(14).keys()) {
                await add(`Fresh ${number}`, 0);
            }

            await updateWhere(
                'transactions',
                { id: shop.id },
                { deleted_at: String(now()) },
            );
            server.hang();

            const read = page.getByText('Older 12', { exact: true }).first();
            let before = 0;

            try {
                await clickLink(page, '/transactions');
                await see(page, 'Corner shop');

                if (size === 'desktop') {
                    await page
                        .locator('[aria-label="Select row"]')
                        .first()
                        .click();
                    await expect(page.locator(bulkBar)).toBeVisible();
                }

                await page.evaluate(() => window.scrollTo(0, 1_000));
                await expect(read).toBeInViewport();
                await page.waitForTimeout(500);
                before = (await read.boundingBox())!.y;
            } finally {
                server.resume();
            }

            await expect(page.locator(notice)).toHaveCount(0);
            // Gone from the fresh rows, so no action may still reach it.
            await expect(page.locator(bulkBar)).toHaveCount(0);
            await expect
                .poll(async () =>
                    Math.abs((await read.boundingBox())!.y - before),
                )
                .toBeLessThan(8);
            await page.evaluate(() => window.scrollTo(0, 0));
            await see(page, 'Fresh 4');
        });
    });
}

test('keeps a search typed over the copy of the transactions', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[3]);
    await visit(page, views[0]);
    server.hang();

    const search = page.getByPlaceholder('Search').first();

    try {
        await clickLink(page, '/transactions');
        await see(page, 'Corner shop');
        await search.fill('nothing');
        await page.waitForTimeout(600);
    } finally {
        server.resume();
    }

    await expect.poll(() => new URL(page.url()).search).toBe('?search=nothing');
    await see(page, 'No transactions found.');
    await expect(search).toHaveValue('nothing');
});

test('never draws a copy from before an edit, which would look undone', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[3]);

    await page.getByText('Corner shop', { exact: true }).first().click();
    await page.locator('#description').fill('My own edit');
    await page.locator('[data-testid="submit-transaction"]').click();
    await see(page, 'My own edit');
    await requestsSettled();
    // A new document, which has to remember that there was an edit.
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await requestsSettled();
    server.hang();

    try {
        await clickLink(page, '/transactions');
        await page.waitForTimeout(1_000);
        await expect(
            page.getByText('Corner shop', { exact: true }),
        ).toHaveCount(0);
    } finally {
        server.resume();
    }

    await see(page, 'My own edit');
});

test('opens the forecast from the copy and moves it to the fresh figures in place', async ({
    page,
    server,
}) => {
    const { user, views } = await seed();
    await loginAs(page, user);
    await page.goto('/dashboard');
    await see(page, views[0].shows);
    await visit(page, views[2]);
    await readyForOffline(page);

    await updateWhere(
        'account_balances',
        { balance: 250000 },
        { balance: 990000 },
    );
    server.hang();

    try {
        const reopened = await coldStart(page, '/forecast');
        await see(reopened, views[2].shows);
        await dontSee(reopened, '$9,900');
        await markMounted(reopened, '[data-test^="forecast-chart"]');
        server.resume();

        await see(reopened, '$9,900');
        await expect(reopened.locator(notice)).toHaveCount(0);
        await expect(reopened.locator('[data-mounted]')).toHaveCount(1);
    } finally {
        server.resume();
    }
});

test('forgets everything on logout, and never opens one user for another', async ({
    page,
}) => {
    const { user, views } = await seed();
    const other = await createUser(
        { currency_code: 'USD', name: 'Someone Else' },
        'onboarded',
        'withoutTwoFactor',
    );
    await auth.signInAndOpenDashboard(page, user);
    await see(page, views[0].shows);
    await visitAll(page, views.slice(1));
    await readyForOffline(page);

    await auth.signOut(page);
    await expect.poll(() => new URL(page.url()).pathname).toBe('/');

    await expect.poll(() => keptOnDevice(page)).toEqual([]);

    await page.goto('/login');
    await auth.signIn(page, other);
    await see(page, 'Dashboard');
    await readyForOffline(page);
    await page.context().setOffline(true);

    const dashboard = await coldStart(page, '/dashboard');
    await expect(
        dashboard.locator('[data-testid=offline-banner]'),
    ).toBeVisible();
    await dontSee(dashboard, 'Everyday Checking');
    const accounts = await coldStart(dashboard, '/accounts');
    await see(accounts, 'This screen needs a connection');
    await dontSee(accounts, 'Everyday Checking');
});

/** Owners of what the offline cache holds. */
function keptOnDevice(page: Page): Promise<string[]> {
    return page.evaluate(
        () =>
            new Promise<string[]>((resolve, reject) => {
                const open = indexedDB.open('whisper_money');
                open.onerror = () => reject(open.error);
                open.onsuccess = () => {
                    const rows = open.result
                        .transaction('inertia_pages')
                        .objectStore('inertia_pages')
                        .getAll();
                    rows.onsuccess = () => {
                        open.result.close();
                        resolve(rows.result.map(({ user_id }) => user_id));
                    };
                };
            }),
    );
}
