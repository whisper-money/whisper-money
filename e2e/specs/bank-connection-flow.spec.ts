import {
    config,
    count,
    createAccount,
    createBankingConnection,
    createUser,
    dontSee,
    enableBanking,
    expect,
    expectPath,
    fresh,
    loginAs,
    now,
    refresh,
    row,
    see,
    test,
} from '../support';

/**
 * End-to-end coverage of the Enable Banking connection flow, with the provider faked
 * so it runs deterministically in CI.
 */
test.beforeEach(async () => {
    // Bypass the Stripe-backed subscription gate; gating itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    await enableBanking.fake();
});

test('connects a bank during onboarding and asks which accounts to keep', async ({
    page,
}) => {
    const user = await createUser(
        { email_verified_at: now(), format_locale: 'es-ES' },
        'notOnboarded',
    );

    await loginAs(page, user);

    // Straight to the accounts step: the questions before it are not what
    // this test is about.
    await page.goto('/onboarding?step=create-account');

    await see(page, "Let's build the picture");
    await page.getByText('Connect a bank', { exact: true }).first().click();
    // No country step: the guess put the country beside the search box.
    await see(page, 'Where do you bank?');
    await see(page, 'Beta');
    // One tap from the list to the handoff, rather than select-then-continue.
    await page.locator('button:has-text("MyInvestor Banco")').click();
    await see(page, 'You’re about to log in at MyInvestor Banco');
    await see(page, 'Your password stays at your bank');
    await see(page, 'This bank is still in beta');
    await page
        .locator('button:has-text("Continue to MyInvestor Banco")')
        .click();
    await expectPath(page, enableBanking.BANK_PAGE);

    await enableBanking.comeBackFrom(page);
    await see(page, 'MyInvestor Banco gave us 2 accounts');

    // Two accounts is a decision, so nothing is created until the user makes it.
    const connection = await row('banking_connections', { user_id: user.id });

    expect(connection.status).toBe('awaiting_mapping');
    expect(connection.aspsp_name).toBe('MyInvestor Banco');
    expect(
        await count('accounts', { banking_connection_id: connection.id }),
    ).toBe(0);

    await page.locator('button:has-text("Track these 2")').click();
    await dontSee(page, 'MyInvestor Banco gave us 2 accounts');

    expect((await fresh(connection)).status).toBe('active');
    expect(
        await count('accounts', { banking_connection_id: connection.id }),
    ).toBe(2);
});

test('connects a bank from settings and maps accounts', async ({ page }) => {
    const user = await createUser({
        email_verified_at: now(),
        onboarded_at: now(),
    });

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Manage your connected bank accounts');
    await page
        .locator('[data-slot="page-header"] button:has-text("Connect Bank")')
        .click();
    await see(page, 'Select the country');
    await page.locator('[role="dialog"] [role="combobox"]').click();
    await page.locator('[role="option"]:has-text("Spain")').click();
    await page.locator('button:has-text("Continue")').click();
    await see(page, 'MyInvestor Banco');
    // MyInvestor is one of the beta connectors.
    await see(page, 'Beta');
    await page
        .locator('[role="dialog"] button:has-text("MyInvestor Banco")')
        .click();
    await page.locator('[role="dialog"] button:has-text("Continue")').click();
    await see(page, 'You will be redirected');
    await see(page, 'This bank is still in beta');
    await page.locator('[role="dialog"] button:has-text("Connect")').click();
    await expectPath(page, enableBanking.BANK_PAGE);

    await enableBanking.comeBackFrom(page);
    await expectPath(page, /^\/open-banking\/connections\//);
    await see(page, 'Map Bank Accounts');

    // An onboarded user lands on the account-mapping screen (status awaiting_mapping).
    const connection = await row('banking_connections', { user_id: user.id });
    expect(connection.status).toBe('awaiting_mapping');
    expect(connection.pending_accounts_data).toHaveLength(2);

    await page.locator('button:has-text("Save & Sync")').click();
    await expectPath(page, '/settings/connections');

    expect((await fresh(connection)).status).toBe('active');
    expect(
        await count('accounts', { banking_connection_id: connection.id }),
    ).toBe(2);
});

test('shows the connected confirmation when the session is lost on return', async ({
    page,
}) => {
    const user = await createUser({
        email_verified_at: now(),
        onboarded_at: now(),
    });

    // A pending connection mid-authorization, identified by its state token.
    const connection = await createBankingConnection(
        {
            user_id: user.id,
            provider: 'enablebanking',
            aspsp_name: 'MyInvestor Banco',
            aspsp_country: 'ES',
            state_token: 'session-lost-token',
        },
        'pending',
    );

    // Hit the callback WITHOUT acting as the user — this is the iOS-PWA case where the
    // bank redirect lands in a browser that has no app session.
    await page.goto(
        '/open-banking/callback?code=fake&state=session-lost-token',
    );

    // The page a bank redirect lands on when it picks a browser the app session
    // does not exist in. It now names the bank and carries a way back.
    await see(page, 'MyInvestor Banco sent you here');
    await see(page, 'The connection worked');
    await see(page, 'Open Whisper');

    // The connection is still finalized server-side (resolved from the state token).
    await refresh(connection);
    expect(connection.status).toBe('awaiting_mapping');
    expect(connection.session_id).not.toBeNull();
});

test('reconnects an expired connection from settings', async ({ page }) => {
    const user = await createUser({
        email_verified_at: now(),
        onboarded_at: now(),
    });

    const connection = await createBankingConnection(
        {
            user_id: user.id,
            provider: 'enablebanking',
            aspsp_name: 'MyInvestor Banco',
            aspsp_country: 'ES',
        },
        'expired',
    );

    // Existing accounts carry the IBANs the faked provider returns, so the reconnect
    // re-matches them by IBAN and refreshes their external ids instead of duplicating.
    for (const iban of [
        'ES1800810602610001111120',
        'ES6200810602620003333338',
    ]) {
        await createAccount({
            user_id: user.id,
            banking_connection_id: connection.id,
            iban: iban,
            currency_code: 'EUR',
        });
    }

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'MyInvestor Banco');
    await see(page, 'Action required');
    await page.getByText('Reconnect', { exact: true }).first().click();
    await expectPath(page, enableBanking.BANK_PAGE);

    await enableBanking.comeBackFrom(page);
    await expectPath(page, '/settings/connections');
    await dontSee(page, 'Action required');

    await refresh(connection);

    expect(connection.status).toBe('active');
    expect(connection.valid_until > String(now())).toBe(true);
    expect(
        await count('accounts', { banking_connection_id: connection.id }),
    ).toBe(2);
    expect(
        await count('accounts', {
            banking_connection_id: connection.id,
            external_account_id: null,
        }),
    ).toBe(0);
});
