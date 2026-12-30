import type { Page } from '@playwright/test';
import { rmSync } from 'node:fs';
import { join } from 'node:path';
import { config, httpRequests, stubHttp } from './app';
import { type Row, row, rows } from './database';
import { now } from './dates';
import {
    attachLabel,
    childOf,
    createAccount,
    createAccountBalance,
    createBank,
    createCategory,
    createLabel,
    createSavingsGoal,
    createTransaction,
    createUser,
    PASSWORD,
} from './factories';
import { requestsSettled } from './in-flight';
import { dontSee, expectScript, see } from './page';
import { ROOT } from './server';

/**
 * Signing in through the form, for the tests that are about it: the cookie that says this browser
 * has signed in before only exists once a login has been through it, and it decides whether a guest
 * is sent to /login or to /register.
 */
export const auth = {
    PASSWORD,

    /** A verified, onboarded user with no two-factor authentication. */
    user: (attributes: Row = {}): Promise<Row> =>
        createUser(attributes, 'onboarded', 'withoutTwoFactor'),

    /** Fills in the login form and submits it, wherever that account lands. */
    async signIn(
        page: Page,
        user: Row,
        password: string = PASSWORD,
    ): Promise<void> {
        await see(page, 'Log in to your account');
        await page.locator('[name="email"]').fill(user.email);
        await page.locator('[name="password"]').fill(password);
        await page.getByTestId('login-button').click();
    },

    async signInAndOpenDashboard(
        page: Page,
        user: Row,
        password: string = PASSWORD,
    ): Promise<void> {
        await page.goto('/login');
        await auth.signIn(page, user, password);
        await see(page, 'Dashboard');
        await requestsSettled();
    },

    /** Through the user menu in the sidebar. */
    async signOut(page: Page): Promise<void> {
        await page
            .getByTestId('sidebar-menu-button')
            .filter({ visible: true })
            .last()
            .click();
        await page.getByTestId('logout-button').click();
    },
};

/** What the savings goal, budget, label, rule and archiving tests start from, in dollars. */
export const planning = {
    user: (): Promise<Row> => createUser({ currency_code: 'USD' }, 'onboarded'),

    async account(user: Row, name: string, type = 'checking'): Promise<Row> {
        const bank = await createBank({ name: `${name} Bank` });

        return createAccount({
            user_id: user.id,
            bank_id: bank.id,
            name,
            type,
            currency_code: 'USD',
        });
    },

    /** A balance a month back, so the charts have something to draw. */
    balance: (account: Row, amount: number): Promise<Row> =>
        createAccountBalance({
            account_id: account.id,
            balance_date: now().subMonth(),
            balance: amount,
        }),

    transaction: (
        user: Row,
        account: Row,
        description: string,
        amount: number,
        categoryId: string | null = null,
    ): Promise<Row> =>
        createTransaction({
            user_id: user.id,
            account_id: account.id,
            category_id: categoryId,
            description,
            amount,
            // Relative to now, and always inside a goal's window.
            transaction_date: now().subDays(3),
        }),

    /** A goal as the create dialog leaves one, with the hidden label that feeds it. */
    async savingsGoal(
        user: Row,
        name: string,
        targetAmount: number,
        targetDate: string | null = null,
    ): Promise<[Row, Row]> {
        const label = await createLabel({
            user_id: user.id,
            name,
            color: 'emerald',
            source: 'saving_goal',
        });
        const goal = await createSavingsGoal({
            user_id: user.id,
            label_id: label.id,
            name,
            target_amount: targetAmount,
            target_date: targetDate,
        });

        return [goal, label];
    },
};

const VALID_CONSENT_DAYS = 90;

/**
 * Enable Banking's API answered over HTTP. The bank's own login is a page of ours that loads
 * without a network: a test that leaves for the bank returns with `comeBackFrom()`.
 */
export const enableBanking = {
    BANK_PAGE: '/privacy',

    async fake(): Promise<void> {
        // The key itself is the server's: see `startServer()`.
        await config({ 'services.enablebanking.enabled': true });

        const api = 'api.enablebanking.com';
        const access = {
            valid_until: now().addDays(VALID_CONSENT_DAYS).toISOString(),
        };

        await stubHttp([
            {
                url: `${api}/aspsps*`,
                json: {
                    // MyInvestor is one of the beta connectors, so the badge and the notice of
                    // the confirm step are on screen.
                    aspsps: ['MyInvestor Banco', 'BBVA'].map((name) => ({
                        name,
                        country: 'ES',
                        logo: null,
                        maximum_consent_validity: 7776000,
                    })),
                },
            },
            {
                url: `${api}/auth`,
                json: {
                    url: enableBanking.BANK_PAGE,
                    authorization_id: 'fake-auth',
                },
            },
            // New account ids on the same IBANs, as a reconnect gets them.
            {
                url: `${api}/sessions`,
                json: {
                    session_id: 'fake-session',
                    aspsp: { name: 'MyInvestor Banco', country: 'ES' },
                    accounts: [
                        'ES1800810602610001111120',
                        'ES6200810602620003333338',
                    ].map((iban, index) => ({
                        uid: `fake-uid-${index}`,
                        currency: 'EUR',
                        name: `MyInvestor Banco account ${index + 1}`,
                        account_id: { iban },
                    })),
                    access,
                },
            },
            // The accounts an existing connection still offers, linked or not.
            {
                url: `${api}/sessions/*`,
                json: {
                    status: 'AUTHORIZED',
                    accounts: [
                        { uid: 'ext-manage-1' },
                        { uid: 'ext-manage-2' },
                    ],
                    access,
                },
            },
            {
                url: `${api}/accounts/ext-manage-2/details`,
                json: {
                    uid: 'ext-manage-2',
                    account_id: { iban: 'ES6200810602620003333338' },
                    currency: 'EUR',
                    name: 'Sabadell Savings',
                },
            },
            {
                url: `${api}/accounts/*/transactions*`,
                json: { transactions: [], continuation_key: null },
            },
            { url: `${api}/accounts/*/balances`, json: { balances: [] } },
            { url: `${api}/*`, status: 404, json: [] },
        ]);
    },

    /** The bank's redirect once the user has logged in there, with the state the app sent it. */
    async comeBackFrom(page: Page): Promise<void> {
        const authorization = (await httpRequests())
            .filter(({ url }) => url.endsWith('api.enablebanking.com/auth'))
            .at(-1);
        const { state } = JSON.parse(authorization?.body ?? '{}');

        await page.goto(`/open-banking/callback?code=fake&state=${state}`);
    },
};

/** A 1x1 PNG in place of each share card, so nothing starts a browser to draw them. */
export async function fakeCardBrowser(): Promise<void> {
    await config({
        'monthly_summary.node_binary': join(
            ROOT,
            'e2e/support/bin/fake-card-browser.mjs',
        ),
    });
}

/**
 * Deletes the cards this test's summaries and medals left in the storage folder. The server draws a
 * card while it answers the page's request for the picture, so those have to finish first: one still
 * running would write into the folder while it is deleted, or bring it back.
 */
export async function forgetStoredCards(): Promise<void> {
    await requestsSettled();

    const storage = join(ROOT, 'storage/app');
    const folders = [
        ...(await rows('monthly_summaries')).map(({ id }) =>
            join(storage, 'public/monthly-summaries', id),
        ),
        ...(await rows('users')).map(({ id }) =>
            join(storage, 'private/achievements/v1', id),
        ),
    ];

    folders.forEach((folder) =>
        rmSync(folder, { recursive: true, force: true }),
    );
}

/** The rows a page of /transactions holds. */
export const PAGE_SIZE = 50;

/**
 * What the /transactions tests start from: two accounts, four categories, two labels and eight
 * movements with everything pinned, so each filter narrows the list to a known set of rows. The
 * dates are absolute: nothing the page draws depends on today.
 */
export type TransactionsPage = {
    user: Row;
    checking: Row;
    savings: Row;
    groceries: Row;
    transport: Row;
    utilities: Row;
    salary: Row;
    holiday: Row;
    commute: Row;
    /** A movement of this user's, in the checking account by default. */
    movement: (
        description: string,
        amount: number,
        date: string,
        category?: Row | null,
        account?: Row,
    ) => Promise<Row>;
    movementNamed: (description: string) => Promise<Row>;
    /** One movement a day going back from 20 March 2026, for more than a page. */
    addOlderMovements: (total: number) => Promise<void>;
};

export async function seedTransactionsPage(): Promise<TransactionsPage> {
    const user = await createUser({}, 'onboarded');
    const bank = await createBank({ name: 'Fixture Bank' });
    const account = (name: string, type: string) =>
        createAccount({ user_id: user.id, bank_id: bank.id, name, type });
    const category = (name: string, type = 'expense') =>
        createCategory({ user_id: user.id, name, type });
    const label = (name: string) => createLabel({ user_id: user.id, name });

    const checking = await account('Everyday Checking', 'checking');
    const savings = await account('Rainy Day Savings', 'savings');
    const groceries = await category('Groceries');
    const transport = await category('Transport');
    const utilities = await category('Utilities');
    const salary = await category('Salary', 'income');
    const holiday = await label('Holiday');
    const commute = await label('Commute');

    const movement: TransactionsPage['movement'] = (
        description,
        amount,
        date,
        category = null,
        account = checking,
    ) =>
        createTransaction({
            user_id: user.id,
            account_id: account.id,
            category_id: category?.id ?? null,
            description,
            amount,
            transaction_date: date,
        });

    await movement('Weekly groceries market', -4210, '2026-05-18', groceries);
    await attachLabel(
        await movement('Monthly train pass', -6500, '2026-05-12', transport),
        commute,
    );
    await movement(
        'Electricity bill May',
        -8300,
        '2026-05-06',
        utilities,
        savings,
    );
    await movement('Salary payment May', 250000, '2026-05-01', salary);
    await attachLabel(
        await movement(
            'Hotel in Lisbon',
            -12000,
            '2026-04-22',
            transport,
            savings,
        ),
        holiday,
    );
    await attachLabel(
        await movement(
            'Taxi to the airport',
            -3400,
            '2026-04-18',
            transport,
            savings,
        ),
        holiday,
    );
    await movement('Coffee subscription', -1500, '2026-04-09', groceries);
    await movement(
        'Gym membership fee',
        -2900,
        '2026-03-27',
        utilities,
        savings,
    );

    return {
        user,
        checking,
        savings,
        groceries,
        transport,
        utilities,
        salary,
        holiday,
        commute,
        movement,
        movementNamed: (description) =>
            row('transactions', { user_id: user.id, description }),
        addOlderMovements: async (total) => {
            const last = new Date('2026-03-20T00:00:00Z').getTime();

            await createTransaction.many(total, (index) => ({
                user_id: user.id,
                account_id: checking.id,
                category_id: groceries.id,
                description: `Older movement ${String(index + 1).padStart(2, '0')}`,
                amount: -1000,
                transaction_date: new Date(last - index * 86_400_000)
                    .toISOString()
                    .slice(0, 10),
            }));
        },
    };
}

/** "Load more" is an ordinary button the infinite scroll may press first. */
export function clickLoadMore(page: Page): Promise<void> {
    return expectScript(
        page,
        `() => {
            const button = [...document.querySelectorAll('button')]
                .find((element) => element.textContent.trim() === 'Load more');
            button?.click();

            return Boolean(button);
        }`,
    );
}

export async function createAccountViaUI(
    page: Page,
    displayName: string,
    bankName: string,
    type = 'Checking',
    currency = 'USD',
): Promise<void> {
    await see(page, 'View and manage your bank accounts');
    await page.getByText('Create Account', { exact: true }).first().click();
    await page.getByText('Manual', { exact: true }).first().click();
    await page.locator('#display_name').fill(displayName);
    await page.locator('[data-testid="bank-select"]').click();
    await page.getByPlaceholder('Search bank...').fill(bankName);
    await page.getByText(bankName, { exact: true }).first().click();
    await page.locator('button[name="type"]').click();
    await page.locator(`[role="option"]:has-text("${type}")`).click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator(`[role="option"]:has-text("${currency}")`).click();
    await page.locator('[data-testid="submit-account"]').click();
    await dontSee(
        page,
        'Create a bank account, loan, or property to track it manually.',
    );
}

export async function createCategoryViaUI(
    page: Page,
    name: string,
    color = 'green',
    type = 'Expense',
): Promise<void> {
    await page.getByText('Create Category', { exact: true }).first().click();
    await page.locator('[name="name"]').fill(name);
    await page.getByText('Select an icon', { exact: true }).first().click();
    await page.getByRole('option').first().click();
    await page.getByText('Select a color', { exact: true }).first().click();
    await page.locator(`[role="option"]:has-text("${color}")`).click();
    await page.getByText('Select a type', { exact: true }).first().click();
    await page.locator(`[role="option"]:has-text("${type}")`).click();
    await page.locator('button[type="submit"]').click();
    await dontSee(page, 'Add a new category to organize your transactions.');
}

/**
 * Seven months of charges as seen today: a gym, Netflix (dearer in the last two months), a salary
 * and a transfer to savings every month, and a home insurance every quarter.
 */
export async function recurringChargesHistory(user: Row): Promise<void> {
    const date = (monthsAgo: number, daysBefore: number) =>
        now().subMonths(monthsAgo).subDays(daysBefore).toDateString();
    const account = (name: string, type: string) =>
        createAccount({ user_id: user.id, name, type, currency_code: 'EUR' });
    const category = (name: string, type: string) =>
        createCategory({ user_id: user.id, name, type });

    const checking = await account('Checking', 'checking');
    const savings = await account('Savings', 'savings');
    await createAccountBalance({
        account_id: checking.id,
        balance_date: date(0, 1),
        balance: 500000,
    });

    const leisure = await category('Leisure', 'expense');
    const streaming = await createCategory(
        { name: 'Streaming' },
        childOf(leisure),
    );
    const insurance = await category('Insurance', 'expense');
    const salary = await category('Salary', 'income');
    const transfer = await category('Transfer', 'transfer');

    const charge = (
        account: Row,
        transactionDate: string,
        amount: number,
        description: string,
        category: Row,
        counterpart: Row,
    ) =>
        createTransaction({
            user_id: user.id,
            account_id: account.id,
            category_id: category.id,
            description,
            transaction_date: transactionDate,
            amount,
            currency_code: 'EUR',
            ...counterpart,
        });

    for (const months of [6, 5, 4, 3, 2, 1, 0]) {
        await charge(checking, date(months, 24), -4500, 'GYM', leisure, {
            creditor_name: 'Basic Fit',
        });
        await charge(
            checking,
            date(months, 21),
            months >= 2 ? -1499 : -1599,
            'NETFLIX.COM',
            streaming,
            { creditor_name: 'Netflix' },
        );
        await charge(checking, date(months, 25), 250000, 'NOMINA', salary, {
            debtor_name: 'ACME',
        });
        await charge(
            checking,
            date(months, 16),
            -50000,
            'TO SAVINGS',
            transfer,
            { creditor_name: 'Me' },
        );
        await charge(
            savings,
            date(months, 16),
            50000,
            'FROM CHECKING',
            transfer,
            { debtor_name: 'Me' },
        );
    }

    for (const months of [9, 6, 3, 0]) {
        await charge(
            checking,
            date(months, 14),
            -30000,
            'MAPFRE HOGAR',
            insurance,
            { creditor_name: 'Mapfre' },
        );
    }
}
