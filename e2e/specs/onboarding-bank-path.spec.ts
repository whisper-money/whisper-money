import {
    ANIMATIONS_SETTLED,
    config,
    createAccount,
    createBankingConnection,
    createCategory,
    createTransaction,
    createUser,
    dontSee,
    enableBanking,
    expect,
    expectScript,
    fake,
    fresh,
    loginAs,
    now,
    type Row,
    screenshot,
    see,
    test,
} from '../support';

/**
 * The screens of the bank path no other browser test reaches, captured at
 * phone width. The picker, the handoff and the other-device return are walked
 * in bank-connection-flow.spec.ts, the wait in onboarding-step-interactions.spec.ts
 * and the refusal in onboarding-flow.spec.ts. The provider is faked, exactly as in
 * bank-connection-flow.spec.ts, so the catalogue and the callback are
 * deterministic in CI.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });

    await enableBanking.fake();
});

/** Spain is connectable, so the picker opens on its banks rather than asking. */
async function spanishUser(): Promise<Row> {
    return await createUser(
        {
            email_verified_at: now(),
            currency_code: 'EUR',
            format_locale: 'es-ES',
        },
        'notOnboarded',
    );
}

test('captures the full country list behind the country control', async ({
    page,
}) => {
    await loginAs(page, await spanishUser());

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, "Let's build the picture");
    await page.getByText('Connect a bank', { exact: true }).first().click();
    await see(page, 'Where do you bank?');
    await page.locator('button:has-text("España")').click();
    await see(page, 'Which country is the account in?');
    await see(page, 'Guessed from your settings');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'bank-country');
});

// A user whose region we cannot connect in gets the full list as the first
// screen, which is the only case the country is still a step of its own.
test('opens on the country list when the guess finds nothing connectable', async ({
    page,
}) => {
    await loginAs(
        page,
        await createUser(
            { email_verified_at: now(), format_locale: 'en-US' },
            'notOnboarded',
        ),
    );

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, "Let's build the picture");
    await page.getByText('Connect a bank', { exact: true }).first().click();
    await see(page, 'Which country is the account in?');
    await dontSee(page, 'Guessed from your settings');
});

test('captures the account chooser a bank comes back with', async ({
    page,
}) => {
    const user = await spanishUser();

    const connection = await createBankingConnection(
        {
            user_id: user.id,
            aspsp_name: 'BBVA',
            aspsp_logo: null,
            pending_accounts_data: [
                {
                    uid: 'ext-1',
                    name: 'Cuenta Nómina',
                    currency: 'EUR',
                    account_id: { iban: 'ES2100750000000000004417' },
                },
                {
                    uid: 'ext-2',
                    name: 'Tarjeta Crédito',
                    currency: 'EUR',
                    account_id: { iban: 'ES2100750000000000008802' },
                },
                {
                    uid: 'ext-3',
                    name: 'Cuenta Ahorro',
                    currency: 'EUR',
                    account_id: { iban: 'ES2100750000000000001120' },
                },
                {
                    uid: 'ext-4',
                    name: 'Cuenta Comunidad',
                    currency: 'EUR',
                    account_id: { iban: 'ES2100750000000000000093' },
                },
            ],
        },
        'awaitingMapping',
    );

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, 'BBVA gave us 4 accounts');
    await see(page, '•••• 4417 · EUR');
    // Everything is in until the user says otherwise; leaving one out is the
    // whole point of the screen.
    await page.locator('button:has-text("Cuenta Comunidad")').click();
    await see(page, 'Track these 3');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'bank-which-accounts');

    expect((await fresh(connection)).status).toBe('awaiting_mapping');
});

// The give-up screen is five minutes of real waiting away, so the page's own
// clock is moved past the deadline instead. Only `Date.now` is patched: the poll
// timer keeps running, reads the faked clock on its next tick and stalls.
test('captures the stuck state, with a way out of it', async ({ page }) => {
    const user = await spanishUser();

    const connection = await createBankingConnection({
        user_id: user.id,
        aspsp_name: 'BBVA',
        status: 'active',
        last_synced_at: null,
    });

    const account = await createAccount({
        user_id: user.id,
        banking_connection_id: connection.id,
        currency_code: 'EUR',
    });

    const category = await createCategory({ user_id: user.id });

    for (const month of [0, 1, 2]) {
        await createTransaction.many(4, () => ({
            user_id: user.id,
            account_id: account.id,
            category_id: category.id,
            creditor_name: `Merchant ${month}`,
            transaction_date: now().subMonths(month).toDateString(),
        }));
    }

    // Opening the app would sync it, and a finished sync is never stuck.
    await fake('jobs');

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=syncing');
    await see(page, 'Reading your history');

    await page.evaluate(`window.Date.now = () => ${Date.now() + 600 * 1000};`);

    await see(page, 'BBVA is taking its time');
    await see(page, 'Already in');
    await see(page, '12 transactions');
    await see(page, 'Carry on with 3 months');
    await see(page, 'Wait for the full year');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'bank-taking-its-time');
});
