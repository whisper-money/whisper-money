import {
    ANIMATIONS_SETTLED,
    config,
    createAccount,
    createUser,
    dontSee,
    enableBanking,
    expectScript,
    loginAs,
    now,
    type Row,
    screenshot,
    see,
    test,
} from '../support';

/**
 * The broker path at phone width: the section under the banks, the list the hub
 * opens, and the credential form each provider ends on.
 *
 * The change is what these look like, so the PR is reviewed on them rather than
 * on the diff. The bank catalogue is faked exactly as in
 * {@see onboarding-bank-path.spec.ts}, so the picker behind the section is
 * deterministic in CI.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });

    await enableBanking.fake();
});

/** Indexa is only offered from Spain, which is where the design places it. */
async function brokerUser(): Promise<Row> {
    return await createUser(
        {
            email_verified_at: now(),
            currency_code: 'EUR',
            format_locale: 'es-ES',
        },
        'notOnboarded',
    );
}

/** The hub's second state, which is the one that asks for what is missing. */
async function userWithAnAccount(): Promise<Row> {
    const user = await brokerUser();

    await createAccount({ user_id: user.id, currency_code: 'EUR' });

    return user;
}

test('captures the brokers sitting under the banks in the picker', async ({
    page,
}) => {
    await loginAs(page, await brokerUser());

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, "Let's build the picture");
    await page.getByText('Connect a bank', { exact: true }).first().click();
    await see(page, 'Where do you bank?');
    await see(page, 'Brokers and exchanges');
    // What each one hands over, before the user spends a screen on it.
    await see(page, 'holdings, not transactions');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'broker-section');
});

test('captures the list the hub opens on a pension or a broker', async ({
    page,
}) => {
    await loginAs(page, await userWithAnAccount());

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, "What's missing?");
    await page
        .getByText('A pension or a broker', { exact: true })
        .first()
        .click();
    await see(page, 'Which broker or fund?');
    await see(page, 'Indexa Capital');
    await see(page, 'Coinbase');
    await see(page, 'Interactive Brokers');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'broker-list');
});

test('captures the credential form, saying no transactions are coming', async ({
    page,
}) => {
    await loginAs(page, await userWithAnAccount());

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, "What's missing?");
    await page
        .getByText('A pension or a broker', { exact: true })
        .first()
        .click();
    await see(page, 'Which broker or fund?');
    await page.locator('button:has-text("Indexa Capital")').click();
    await see(page, 'Connect Indexa Capital');
    await see(page, 'Where to find it');
    await see(page, 'Read-only, always');
    await see(page, 'No transactions');
    await see(
        page,
        'Stored encrypted. Revoke it from Indexa Capital whenever you like.',
    );
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'broker-connect');
});

// Wise is the one connector here that does hand over movements, and promising
// a user no transactions when they are coming is the same bug in reverse.
test('captures the one provider that does bring movements in', async ({
    page,
}) => {
    await loginAs(page, await userWithAnAccount());

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, "What's missing?");
    await page
        .getByText('A pension or a broker', { exact: true })
        .first()
        .click();
    await see(page, 'Which broker or fund?');
    await page.locator('button:has-text("Wise")').click();
    await see(page, 'Connect Wise');
    await see(page, 'balance lands in your net worth');
    await dontSee(page, 'No transactions');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'broker-connect-wise');
});
