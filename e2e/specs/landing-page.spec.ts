import {
    config,
    createUser,
    expect,
    expectPath,
    expectScript,
    loginAs,
    see,
    test,
} from '../support';

test('keeps a signed-in visitor on the landing page', async ({ page }) => {
    await loginAs(page, await createUser({}, 'onboarded'));

    await page.goto('/');

    // The wait is the point: a client-side redirect would fire on a timer, so
    // asserting the path immediately would pass even with one in place.
    await page.waitForTimeout(4000);
    await expectPath(page, '/');
    await see(page, 'Whisper Money');
});

test('carries the pricing card plan into registration, and nothing else does', async ({
    page,
}) => {
    // The pricing section only renders when there is something to sell.
    await config({ 'subscriptions.enabled': true });

    await page.goto('/#pricing');

    // The whole feature hinges on this split: only the two pricing cards name a
    // plan, so every other entry point keeps the untouched onboarding.
    await expect(
        page.locator('#pricing a[href="/register?plan=free"]'),
    ).toBeAttached();
    await expect(
        page.locator('#pricing a[href="/register?plan=paid"]'),
    ).toBeAttached();
    await expect(page.locator('a[href="/register"]').first()).toBeAttached();
});

test('sends the plan to the server as a hidden field on the register form', async ({
    page,
}) => {
    await page.goto('/register?plan=free');

    await expect(page.locator('input[name="signup_plan"]')).toHaveAttribute(
        'value',
        'free',
    );
});

const PRODUCT_VIDEOS: Record<string, [string, 'light' | 'dark', string]> = {
    'english, light': ['?lang=en', 'light', 'product-en-light'],
    'english, dark': ['?lang=en', 'dark', 'product-en-dark'],
    'spanish, light': ['?lang=es', 'light', 'product-es-light'],
    'spanish, dark': ['?lang=es', 'dark', 'product-es-dark'],
    'french falls back to english': ['?lang=fr', 'light', 'product-en-light'],
};

for (const [name, [query, scheme, video]] of Object.entries(PRODUCT_VIDEOS)) {
    test(`plays the product video in the visitor language and color scheme (${name})`, async ({
        page,
    }) => {
        await page.emulateMedia({ colorScheme: scheme });
        await page.goto(`/${query}`);

        const selector = '[data-slot="hero-video"] video';

        // Muted and inline are what let iOS Safari autoplay it at all.
        await expect(page.locator(selector)).toBeAttached();
        await expect(page.locator(selector)).toHaveAttribute(
            'src',
            `/images/landing_videos/${video}.mp4`,
        );
        await expect(page.locator(selector)).toHaveAttribute(
            'poster',
            `/images/landing_videos/${video}.jpg`,
        );
        await expectScript(
            page,
            `document.querySelector('${selector}').muted`,
            true,
        );
        await expectScript(
            page,
            `document.querySelector('${selector}').loop`,
            true,
        );
        await expectScript(
            page,
            `document.querySelector('${selector}').playsInline`,
            true,
        );
        await expectScript(
            page,
            `document.querySelector('${selector}').controls`,
            false,
        );
        await expectScript(
            page,
            'document.querySelectorAll(\'[data-slot="hero-video"] video\').length',
            1,
        );
    });
}

test('swaps the video when the appearance changes', async ({ page }) => {
    await page.emulateMedia({ colorScheme: 'light' });
    await page.goto('/?lang=es');

    const selector = '[data-slot="hero-video"] video';

    await expect(page.locator(selector)).toHaveAttribute(
        'src',
        '/images/landing_videos/product-es-light.mp4',
    );

    await page.evaluate("document.documentElement.classList.add('dark')");

    await expect(page.locator(selector)).toHaveAttribute(
        'src',
        '/images/landing_videos/product-es-dark.mp4',
    );
    await expectScript(
        page,
        `document.querySelectorAll('${selector}').length`,
        1,
    );
});

test('plays the full tour in a dialog and resumes the hero loop when it closes', async ({
    page,
}) => {
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.goto('/?lang=es');

    const hero = '[data-slot="hero-video"] video';
    const tour = '[data-slot="product-tour-video"]';

    // The card itself is the button; its label is translated, the slot is not.
    await page.locator('[data-slot="hero-video"]').click();
    await expect(page.locator(tour)).toBeAttached();
    await expect(page.locator(tour)).toHaveAttribute(
        'src',
        '/images/landing_videos/product-es-dark.mp4',
    );
    // Not muted: the visitor asked for it, so it plays its audio once the
    // renders carry a track. Native controls are the only sound toggle.
    await expectScript(page, `document.querySelector('${tour}').muted`, false);
    await expectScript(
        page,
        `document.querySelector('${tour}').controls`,
        true,
    );
    await expectScript(page, `document.querySelector('${hero}').paused`, true);
    await page.locator(tour).press('Escape');
    // Radix keeps the content mounted through its exit animation.
    await page.waitForTimeout(1000);
    await expect(page.locator(tour)).toHaveCount(0);
    await expectScript(page, `document.querySelector('${hero}').paused`, false);
});

test('shows every guest the custom dashboards block right after the starred-by strip', async ({
    page,
}) => {
    await page.goto('/?lang=en');
    await see(page, 'Ask for a chart. It lands on your dashboard.');
    await expect(
        page.locator('a[href="/documentation/custom-dashboards"]'),
    ).toBeAttached();
    // Third section of the page: after the hero and the "Starred on GitHub by people at" strip.
    await expectScript(
        page,
        "document.querySelector('main').children[1].getAttribute('aria-label')",
        'Starred on GitHub by people at',
    );
    await expectScript(
        page,
        "document.querySelector('main').children[2].getAttribute('aria-labelledby')",
        'custom-dashboards-heading',
    );
});

test('mentions Trade Republic, MyInvestor and Indexa Capital in the import card', async ({
    page,
}) => {
    await page.goto('/?lang=en');
    await see(page, 'Also Trade Republic, MyInvestor and Indexa Capital');
    await expect(
        page.locator('img[src="/images/banks/logos/myinvestor.png"]'),
    ).toBeAttached();
    await expect(
        page.locator('img[src="/images/banks/logos/indexa-capital.jpg"]'),
    ).toBeAttached();
});

test('mentions the brokers in Spanish', async ({ page }) => {
    await page.goto('/?lang=es');
    await see(page, 'También Trade Republic, MyInvestor e Indexa Capital');
});
