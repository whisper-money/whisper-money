import { expect, type Page } from '@playwright/test';
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { ROOT } from './server';

type Text = string | number;

/** Some visible element has this text, whole or in part. */
export async function see(page: Page, text: Text): Promise<void> {
    await expect(
        page.getByText(String(text)).filter({ visible: true }).first(),
    ).toBeVisible();
}

export async function dontSee(page: Page, text: Text): Promise<void> {
    await expect(
        page.getByText(String(text)).filter({ visible: true }),
    ).toHaveCount(0);
}

/** Matches a text that has this one anywhere in it. */
export function containing(text: string): RegExp {
    return new RegExp(text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
}

export async function expectPath(
    page: Page,
    path: string | RegExp,
): Promise<void> {
    await expect
        .poll(() => new URL(page.url()).pathname)
        .toMatch(typeof path === 'string' ? exactly(path) : path);
}

function exactly(text: string): RegExp {
    return new RegExp(`^${containing(text).source}$`);
}

/** The URL has this query parameter; with a `null` value, it must not. */
export async function expectQuery(
    page: Page,
    name: string,
    value?: string | null,
): Promise<void> {
    const parameter = () => new URL(page.url()).searchParams.get(name);

    if (value === undefined) {
        await expect.poll(parameter).not.toBeNull();
    } else {
        await expect.poll(parameter).toBe(value);
    }
}

/** A JavaScript expression, or function, ends up with this value in the page. */
export async function expectScript(
    page: Page,
    expression: string,
    expected: unknown = true,
): Promise<void> {
    const isFunction = /^\s*(\(\) =>|function)/.test(expression);
    const script = isFunction ? `(${expression})()` : expression;

    await expect.poll(() => page.evaluate(script)).toEqual(expected);
}

/** No animation is running, but for the ones that never end. */
export const ANIMATIONS_SETTLED =
    "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getTiming().iterations === Infinity)";

/** Leaves a picture of the screen in `e2e/screenshots`, when asked to with `E2E_SCREENSHOTS=1`. */
export async function screenshot(page: Page, name: string): Promise<void> {
    if (!process.env.E2E_SCREENSHOTS) {
        return;
    }

    const directory = join(ROOT, 'e2e/screenshots');
    mkdirSync(directory, { recursive: true });
    await page.screenshot({
        path: join(directory, `${name}.png`),
        fullPage: true,
    });
}

const phone = { isMobile: true, hasTouch: true };

export const iPhoneSE = {
    ...phone,
    viewport: { width: 320, height: 568 },
    deviceScaleFactor: 2,
};

export const iPhone14Pro = {
    ...phone,
    viewport: { width: 393, height: 852 },
    deviceScaleFactor: 3,
};

export const iPhone15 = {
    ...phone,
    viewport: { width: 390, height: 844 },
    deviceScaleFactor: 3,
};

/**
 * Types into an `AmountInput`, until it sticks. A menu or a dialog that is still closing or opening
 * can take the focus away for a moment, and the field rewrites its text when it loses it.
 */
export async function fillAmount(
    page: Page,
    selector: string,
    amount: string,
): Promise<void> {
    const field = page.locator(selector);

    await expect(async () => {
        await field.focus();
        await field.fill(amount);
        await page.waitForTimeout(150);
        await expect(field).toBeFocused({ timeout: 1 });
        await expect(field).toHaveValue(amount, { timeout: 1 });
    }).toPass({ timeout: 15_000 });
}
