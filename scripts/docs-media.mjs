// What the documentation's screenshots and videos both need: the account they
// are recorded against, a server of their own, and signing in to it.
//
// Both are always recorded in English, whatever language the page embedding them
// is written in, and both run against `demo:reset` data so the figures are
// plausible and the same every time.
//
// The server is the one the browser tests start (e2e/support/server.ts): this
// checkout's binary, on a free port and a database of its own, so a recording
// never shows another branch's app nor touches your local data. It needs what
// they need: see "Documentation screenshots and videos" in rust/README.md.

import { execFileSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { existsSync } from 'node:fs';
import process from 'node:process';
import { chromium } from 'playwright';
import { startServer } from '../e2e/support/server.ts';

export const OUT_DIR = 'public/docs/documentation';
export const EMAIL = 'docs-media@example.test';
export const PASSWORD = 'password123456';
export const HEADLESS = process.env.HEADLESS !== '0';

/** Names the database, past any number a Playwright worker gets. */
const WORKER = 900;

let server;

/** Starts the server and resolves to its address. */
export async function startDocsServer() {
    if (!existsSync('public/build/manifest.json')) {
        throw new Error('The frontend is not built: run `bun run build`.');
    }

    if (!process.env.E2E_SERVER_BINARY) {
        execFileSync('cargo', ['build', '--features', 'test-hooks'], {
            cwd: 'rust',
            stdio: 'inherit',
        });
    }

    log('starting the server');
    server = await startServer(WORKER, WORKER);
    // Opens the AI column suggestions, whose answers the screenshots fake.
    await hook('config', { 'services.typesafe.enabled': true });

    return server.url;
}

export async function stopDocsServer() {
    await server?.stop();
}

/** Runs one of the app's console commands. */
export function command(...args) {
    return server.command(...args);
}

async function hook(path, body) {
    const response = await fetch(`${server.url}/_test/${path}`, {
        method: 'POST',
        headers: {
            Accept: 'application/json',
            'Content-Type': 'application/json',
        },
        body: JSON.stringify(body),
    });

    if (!response.ok) {
        throw new Error(
            `/_test/${path} answered ${response.status}: ${await response.text()}`,
        );
    }

    return response;
}

function literal(value) {
    if (value === null || value === undefined) {
        return 'NULL';
    }

    if (typeof value === 'number') {
        return String(value);
    }

    const text =
        value instanceof Date
            ? value.toISOString().slice(0, 19).replace('T', ' ')
            : typeof value === 'string'
              ? value
              : JSON.stringify(value);

    return `'${text.replace(/[\\']/g, '\\$&')}'`;
}

/** Fills a query's `?` with the values, quoted. */
function bind(query, values) {
    let index = 0;

    return query.replace(/\?/g, () => literal(values[index++]));
}

export async function select(query, ...values) {
    const response = await hook('sql', { select: bind(query, values) });

    return (await response.json()).rows;
}

/** The first row a query finds, which has to exist. */
export async function first(query, ...values) {
    const [row] = await select(query, ...values);

    if (!row) {
        throw new Error(`Nothing found by: ${bind(query, values)}`);
    }

    return row;
}

export async function execute(query, ...values) {
    await hook('sql', { execute: bind(query, values) });
}

/** Writes a row, with an id and timestamps unless given, and resolves to it. */
export async function insert(table, values) {
    const now = new Date();
    const row = {
        id: randomUUID(),
        created_at: now,
        updated_at: now,
        ...values,
    };
    const columns = Object.keys(row);

    await execute(
        `INSERT INTO ${table} (${columns.join(', ')})
         VALUES (${columns.map(() => '?').join(', ')})`,
        ...Object.values(row),
    );

    return row;
}

/** The account the media is recorded against. */
export function docsUser() {
    return first('SELECT * FROM users WHERE email = ?', EMAIL);
}

/** What every row of the account carries: whose it is, and in which space. */
export function owned(user) {
    return { user_id: user.id, space_id: user.current_space_id };
}

/** A movement on an account and, when given one, the label it carries. */
export async function insertTransaction(user, account, values, labelId = null) {
    const transaction = await insert('transactions', {
        ...owned(user),
        account_id: account.id,
        currency_code: account.currency_code,
        source: 'manually_created',
        ...values,
    });

    if (labelId !== null) {
        await insert('label_transaction', {
            label_id: labelId,
            transaction_id: transaction.id,
        });
    }

    return transaction;
}

/** A goal and the label its contributions carry, as the app creates them. */
export async function insertGoal(user, color, values) {
    const label = await insert('labels', {
        ...owned(user),
        name: values.name,
        color,
        source: 'saving_goal',
    });

    return insert('savings_goals', {
        ...owned(user),
        label_id: label.id,
        ...values,
    });
}

/** Deletes the account's goals, and the label of the one with this name. */
export async function deleteGoals(user, labelName) {
    await execute('DELETE FROM savings_goals WHERE user_id = ?', user.id);
    await execute(
        'DELETE FROM labels WHERE user_id = ? AND name = ?',
        user.id,
        labelName,
    );
}

/** A request to the app as the account, outside the browser. */
export async function requestAs(user, method, path, body = {}) {
    const session = await hook('login-as', { user_id: user.id });
    const response = await fetch(`${server.url}${path}`, {
        method,
        redirect: 'manual',
        headers: {
            Accept: 'application/json',
            'Content-Type': 'application/json',
            // What the app takes in place of a CSRF token.
            'Sec-Fetch-Site': 'same-origin',
            Cookie: session.headers
                .getSetCookie()
                .map((cookie) => cookie.split(';')[0])
                .join('; '),
        },
        body: JSON.stringify(body),
    });

    if (response.status >= 400) {
        throw new Error(
            `${method} ${path} answered ${response.status}: ${await response.text()}`,
        );
    }
}

export function daysAgo(days) {
    const date = new Date();
    date.setUTCDate(date.getUTCDate() - days);

    return date;
}

/** A day of the month this many months ago; the month's last one if it is shorter. */
export function dayOfMonth(monthsAgo, day) {
    const now = new Date();
    const year = now.getUTCFullYear();
    const month = now.getUTCMonth() - monthsAgo;
    const lastDay = new Date(Date.UTC(year, month + 1, 0)).getUTCDate();

    return new Date(Date.UTC(year, month, Math.min(day, lastDay)));
}

/** Today's day of the month, this many months ago. */
export function monthsAgo(months) {
    return dayOfMonth(months, new Date().getUTCDate());
}

export function log(message) {
    process.stdout.write(`  ${message}\n`);
}

/** Seed the shared account, in English whatever the reader's language. */
export async function seedAccount() {
    log(`seeding ${EMAIL}`);
    await command('demo:reset', `--email=${EMAIL}`, `--password=${PASSWORD}`);
    await execute("UPDATE users SET locale = 'en' WHERE email = ?", EMAIL);
}

export async function login(page, baseUrl) {
    await page.goto(`${baseUrl}/login`, { waitUntil: 'domcontentloaded' });
    await page.getByRole('textbox', { name: 'Email address' }).fill(EMAIL);
    await page.getByRole('textbox', { name: 'Password' }).fill(PASSWORD);
    await page.locator('[data-test="login-button"]').click();
    await page.waitForURL((url) => !url.pathname.startsWith('/login'), {
        timeout: 20000,
    });
}

export async function launchBrowser() {
    try {
        return await chromium.launch({ headless: HEADLESS });
    } catch {
        // The bundled headless shell is a slow download on a fresh machine;
        // the system Chrome is already there.
        return await chromium.launch({ headless: HEADLESS, channel: 'chrome' });
    }
}

/**
 * The cookie the app reads its theme from before it consults the operating
 * system, so a recording's theme leaves nothing to chance.
 */
export function themeCookie(theme) {
    return {
        cookies: [
            {
                name: 'appearance',
                value: theme,
                domain: '127.0.0.1',
                path: '/',
                expires: -1,
                httpOnly: false,
                secure: false,
                sameSite: 'Lax',
            },
        ],
        origins: [],
    };
}
