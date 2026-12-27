import {
    config,
    count,
    createAccount,
    createBankingConnection,
    createTransaction,
    createUser,
    credentialsRejected,
    decrypt,
    dontSee,
    enableBanking,
    expect,
    expectPath,
    fake,
    fresh,
    loginAs,
    now,
    refresh,
    type Row,
    row,
    rows,
    see,
    stubHttp,
    test,
} from '../support';

/**
 * The connections settings screen and the manage-accounts screen behind it:
 * disconnecting, syncing on demand, updating an API key, connecting a broker and
 * moving an account in and out of a connection.
 *
 * Connecting a bank from onboarding or settings, the lost-session return screen
 * and reconnecting an expired connection live in
 * bank-connection-flow.spec.ts and are not repeated here.
 */
/** `EXPIRY_WARNING_DAYS` of the banking connections: inside it, a consent is expiring soon. */
const EXPIRY_WARNING_DAYS = 7;

test.beforeEach(async () => {
    // Bypass the Stripe-backed subscription gate; gating itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    await enableBanking.fake();
});

/**
 * An onboarded user sitting on the connections screen.
 */
async function connectionsUser(): Promise<Row> {
    return await createUser({ email_verified_at: now() }, 'onboarded');
}

/**
 * A live EnableBanking connection with a fixed name, so assertions can name it.
 */
async function connectionsBankConnection(
    user: Row,
    attributes: Row = {},
): Promise<Row> {
    return await createBankingConnection({
        user_id: user.id,
        provider: 'enablebanking',
        aspsp_name: 'Banco de Sabadell',
        aspsp_country: 'ES',
        ...attributes,
    });
}

/**
 * An account fed by the connection. Checking, so the manage-accounts screen
 * accepts it as a sync destination.
 */
async function connectionsAccount(
    user: Row,
    connection: Row,
    name: string,
    externalId: string,
): Promise<Row> {
    return await createAccount({
        user_id: user.id,
        banking_connection_id: connection.id,
        external_account_id: externalId,
        name: name,
        type: 'checking',
        currency_code: 'EUR',
    });
}

/**
 * Every Wise endpoint a connect or an inline sync may touch, answered with one
 * personal profile holding a EUR and a USD wallet and no activity.
 */
async function connectionsFakeWise(validToken: boolean = true): Promise<void> {
    await stubHttp([
        { url: '*/v1/profiles/*', json: { activities: [], cursor: null } },
        validToken
            ? {
                  url: '*/v1/profiles',
                  json: [{ id: 36875276, type: 'personal', details: [] }],
              }
            : {
                  url: '*/v1/profiles',
                  status: 401,
                  json: { error: 'unauthorized' },
              },
        {
            url: '*/v2/borderless-accounts*',
            json: [
                {
                    id: 44333087,
                    profileId: 36875276,
                    balances: [
                        { currency: 'EUR', amount: { value: 19.81 } },
                        { currency: 'USD', amount: { value: 4.5 } },
                    ],
                },
            ],
        },
        { url: '*', status: 404, json: [] },
    ]);
}

/**
 * The actions menu on a connection card.
 *
 * Scoped to the card on purpose: the app layout carries dropdown triggers of its
 * own (the sidebar account menu, the page header), and Playwright runs selectors
 * in strict mode, so the bare trigger selector matches three elements and throws.
 * A test that renders more than one card has to narrow this further.
 */
const CONNECTIONS_MENU =
    '[data-slot="card"] [data-slot="dropdown-menu-trigger"]';

test('disconnects a bank and keeps its accounts as manual ones', async ({
    page,
}) => {
    const user = await connectionsUser();
    const connection = await connectionsBankConnection(user);
    const account = await connectionsAccount(
        user,
        connection,
        'Sabadell Main',
        'ext-keep-1',
    );

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Banco de Sabadell');
    await see(page, '1 account');
    await page.locator(CONNECTIONS_MENU).click();
    await page.getByText('Disconnect', { exact: true }).first().click();
    await see(page, 'Disconnect Bank');
    await see(page, 'This connection has 1 associated account(s).');
    await page.getByText('Keep accounts', { exact: true }).first().click();
    await page.locator('[role="dialog"] button:has-text("Disconnect")').click();
    await see(page, 'No bank connections yet.');
    await dontSee(page, 'Banco de Sabadell');

    expect((await fresh(connection)).deleted_at !== null).toBe(true);

    await refresh(account);
    expect(account.deleted_at !== null).toBe(false);
    expect(account.banking_connection_id).toBeNull();
    expect(account.external_account_id).toBeNull();

    // The account survives as a manual one, still on the accounts page.
    await page.goto('/accounts');
    await see(page, 'Sabadell Main');
});

test('only deletes the accounts once the confirmation text matches', async ({
    page,
}) => {
    const user = await connectionsUser();
    const connection = await connectionsBankConnection(user);
    const account = await connectionsAccount(
        user,
        connection,
        'Sabadell Main',
        'ext-delete-1',
    );
    const transaction = await createTransaction({
        user_id: user.id,
        account_id: account.id,
    });

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Banco de Sabadell');
    await page.locator(CONNECTIONS_MENU).click();
    await page.getByText('Disconnect', { exact: true }).first().click();
    await see(page, 'Disconnect Bank');
    await page.getByText('Delete accounts', { exact: true }).first().click();
    await see(page, 'to confirm:');
    // The wrong words leave the connection exactly where it was.
    await page.locator('#confirmation').fill('delete everything');
    await expect(
        page.locator('[role="dialog"] button:has-text("Disconnect")'),
    ).toBeDisabled();
    await page.locator('#confirmation').fill('delete all');
    await expect(
        page.locator('[role="dialog"] button:has-text("Disconnect")'),
    ).toBeEnabled();
    await page.locator('[role="dialog"] button:has-text("Disconnect")').click();
    await see(page, 'No bank connections yet.');

    expect((await fresh(connection)).deleted_at !== null).toBe(true);
    expect(
        (await row('accounts', { id: account.id })).deleted_at !== null,
    ).toBe(true);
    expect(
        (await row('transactions', { id: transaction.id })).deleted_at !== null,
    ).toBe(true);
});

test('syncs a connection on demand and shows the new last-synced time', async ({
    page,
}) => {
    const user = await connectionsUser();
    // A last sync in another year, and no expiry date beside it, so the only
    // date on the card is the one the sync has to move.
    const connection = await connectionsBankConnection(user, {
        last_synced_at: '2020-01-15 09:00:00',
        valid_until: null,
    });
    await connectionsAccount(user, connection, 'Sabadell Main', 'ext-sync-1');

    await loginAs(page, user);

    await page.goto('/settings/connections');

    // QUEUE_CONNECTION=sync, so the job runs inside the request against the
    // faked provider and the card comes back with a fresh timestamp. What the
    // sync imports is the job's own business - the fake serves no movements -
    // so this covers the button, the run and the timestamp on screen, not the
    // contents of a sync.
    await see(page, 'Active');
    await see(page, '2020');
    await page.locator(CONNECTIONS_MENU).click();
    await page.getByText('Sync Now', { exact: true }).first().click();
    await see(page, 'Sync started. Transactions will be updated shortly.');
    await dontSee(page, '2020');
    await see(page, String(now().toDateString().slice(0, 4)));

    expect((await fresh(connection)).last_synced_at).toContain(
        now().toDateString(),
    );
});

test('offers no manual sync while the bank has told us to back off', async ({
    page,
}) => {
    const user = await connectionsUser();
    // The factory's own named state, so the fixture cannot drift from the shape
    // a rate limited connection really has in production.
    const connection = await createBankingConnection(
        { user_id: user.id, aspsp_name: 'Banco de Sabadell' },
        'rateLimited',
    );
    await connectionsAccount(
        user,
        connection,
        'Sabadell Main',
        'ext-backoff-1',
    );

    // Opening the app syncs a backed off connection as an online fetch.
    await fake('jobs');

    await loginAs(page, user);

    await page.goto('/settings/connections');

    // The action is withheld rather than disabled: spending an access call the
    // bank has already refused only buys another refusal.
    await see(page, 'Waiting for the bank');
    await see(
        page,
        'Your bank limits how often we can fetch your data. We will retry automatically.',
    );
    await see(page, 'Next attempt');
    await page.locator(CONNECTIONS_MENU).click();
    await see(page, 'Disconnect');
    await dontSee(page, 'Sync Now');

    expect((await fresh(connection)).last_synced_at).toBeNull();
});

test('offers reconnect instead of sync on an expired connection', async ({
    page,
}) => {
    const user = await connectionsUser();
    const connection = await createBankingConnection(
        {
            user_id: user.id,
            provider: 'enablebanking',
            aspsp_name: 'Banco de Sabadell',
            aspsp_country: 'ES',
        },
        'expired',
    );
    await connectionsAccount(
        user,
        connection,
        'Sabadell Main',
        'ext-expired-1',
    );

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Action required');
    await see(page, 'This connection stopped syncing.');
    await see(page, 'Reconnect');
    await page.locator(CONNECTIONS_MENU).click();
    await see(page, 'Disconnect');
    await dontSee(page, 'Sync Now');
});

test('warns that a consent is expiring soon and renews it from the notice', async ({
    page,
}) => {
    const user = await connectionsUser();
    // Inside the 7-day warning window in lib/banking-connections.ts.
    const connection = await connectionsBankConnection(user, {
        valid_until: now().addDays(3),
    });

    // The IBANs the fake provider hands back, so the reconnect re-matches these
    // accounts instead of duplicating them.
    for (const [index, iban] of [
        'ES1800810602610001111120',
        'ES6200810602620003333338',
    ].entries()) {
        await createAccount({
            user_id: user.id,
            banking_connection_id: connection.id,
            external_account_id: `ext-expiring-${index}`,
            iban: iban,
            currency_code: 'EUR',
            type: 'checking',
        });
    }

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Expiring soon');
    await see(
        page,
        'Your bank only grants access for a limited time, and this permission runs out shortly.',
    );
    await page.getByText('Reconnect', { exact: true }).first().click();
    await expectPath(page, enableBanking.BANK_PAGE);

    await enableBanking.comeBackFrom(page);
    await expectPath(page, '/settings/connections');
    // The renewal leaves the app for the bank and comes back through the
    // callback, so the state of the card is the signal, not the toast: that
    // one has auto-dismissed by the time the round trip finishes.
    await dontSee(page, 'Expiring soon');
    await see(page, 'Active');

    await refresh(connection);
    expect(connection.status).toBe('active');
    expect(new Date(connection.valid_until).getTime()).toBeGreaterThan(
        new Date(now().addDays(EXPIRY_WARNING_DAYS).toISOString()).getTime(),
    );
    expect(
        await count('accounts', { banking_connection_id: connection.id }),
    ).toBe(2);
});

test('updates the API token of a broker connection whose credentials were rejected', async ({
    page,
}) => {
    await connectionsFakeWise();

    const user = await connectionsUser();
    const connection = await createBankingConnection(
        {
            user_id: user.id,
            error_message:
                'Authentication failed. Your credentials may have expired or been revoked.',
        },
        'wise',
        credentialsRejected,
    );
    // A wallet the resumed sync can land a balance on, so this proves the new
    // token is actually used rather than only stored.
    const wallet = await connectionsAccount(
        user,
        connection,
        'Wise Personal EUR',
        '36875276:EUR',
    );

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Wise');
    await see(page, 'Action required');
    await see(page, 'Update its credentials to resume automatic syncing.');
    // The provider's raw message is never what the user reads.
    await dontSee(
        page,
        'Authentication failed. Your credentials may have expired or been revoked.',
    );
    await page.getByText('Update Credentials', { exact: true }).first().click();
    await see(page, 'Enter your new API credentials for Wise.');
    await page
        .locator('#update-wise-api_token')
        .fill('new-valid-wise-token-12345');
    await page
        .locator('[role="dialog"] button:has-text("Update Credentials")')
        .click();
    await see(page, 'Credentials updated. Sync started.');
    await see(page, 'Active');
    await dontSee(page, 'Enter your new API credentials for Wise.');

    await refresh(connection);
    expect(connection.status).toBe('active');
    expect(connection.error_message).toBeNull();
    expect(decrypt(connection.api_token)).toBe('new-valid-wise-token-12345');
    expect(
        (
            await row(
                'account_balances',
                { account_id: wallet.id },
                'balance_date desc',
            )
        ).balance,
    ).toBe(1981);
});

test('updates the key and the secret of an exchange connection', async ({
    page,
}) => {
    await stubHttp([
        {
            url: 'api.binance.com/api/v3/account*',
            json: { balances: [{ asset: 'BTC', free: '1.0', locked: '0.0' }] },
        },
        { url: '*', status: 404, json: [] },
    ]);

    const user = await connectionsUser();
    const connection = await createBankingConnection(
        {
            user_id: user.id,
            error_message:
                'Authentication failed. Your credentials may have expired or been revoked.',
        },
        'binance',
        credentialsRejected,
    );

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Binance');
    await page.getByText('Update Credentials', { exact: true }).first().click();
    await see(page, 'Enter your new API credentials for Binance.');
    await page
        .locator('#update-binance-api_key')
        .fill('new-valid-binance-key-12345');
    await page
        .locator('#update-binance-api_secret')
        .fill('new-valid-binance-secret-12345');
    await page
        .locator('[role="dialog"] button:has-text("Update Credentials")')
        .click();
    await see(page, 'Credentials updated. Sync started.');
    await see(page, 'Active');

    await refresh(connection);
    expect(connection.status).toBe('active');
    expect(decrypt(connection.api_token)).toBe('new-valid-binance-key-12345');
    expect(decrypt(connection.api_secret)).toBe(
        'new-valid-binance-secret-12345',
    );
});

test('keeps the credentials dialog open when the provider rejects the new token', async ({
    page,
}) => {
    await connectionsFakeWise(false);

    const user = await connectionsUser();
    const connection = await createBankingConnection(
        {
            user_id: user.id,
            error_message:
                'Authentication failed. Your credentials may have expired or been revoked.',
        },
        'wise',
        credentialsRejected,
    );

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await page.getByText('Update Credentials', { exact: true }).first().click();
    await see(page, 'Enter your new API credentials for Wise.');
    await page
        .locator('#update-wise-api_token')
        .fill('still-invalid-wise-token-12345');
    await page
        .locator('[role="dialog"] button:has-text("Update Credentials")')
        .click();
    await see(page, 'Invalid credentials. Please check and try again.');
    await see(page, 'Enter your new API credentials for Wise.');

    await refresh(connection);
    expect(connection.status).toBe('error');
    expect(decrypt(connection.api_token)).not.toBe(
        'still-invalid-wise-token-12345',
    );
});

test('connects a broker with an API key from settings', async ({ page }) => {
    await connectionsFakeWise();

    const user = await connectionsUser();

    await loginAs(page, user);

    await page.goto('/settings/connections');

    await see(page, 'Manage your connected bank accounts');
    await page
        .locator('[data-slot="page-header"] button:has-text("Connect Bank")')
        .click();
    await page.locator('[role="dialog"] [role="combobox"]').click();
    await page.locator('[role="option"]:has-text("Spain")').click();
    await page.locator('[role="dialog"] button:has-text("Continue")').click();
    // Wise is offered beside the banks, from CONNECT_PROVIDERS.
    await page.locator('[role="dialog"] button:has-text("Wise")').click();
    await page.locator('[role="dialog"] button:has-text("Continue")').click();
    await see(
        page,
        'Enter your Wise Personal API token to connect your account.',
    );
    await page
        .locator('#connect-wise-api_token')
        .fill('valid-wise-api-token-12345');
    await page.locator('[role="dialog"] button:has-text("Connect")').click();
    // An onboarded user maps the wallets the token turned up before anything
    // is created.
    await see(page, 'Map Bank Accounts');

    const connection = await row('banking_connections', { user_id: user.id });
    expect(connection.status).toBe('awaiting_mapping');
    expect(connection.pending_accounts_data).toHaveLength(2);
    expect(
        await count('accounts', { banking_connection_id: connection.id }),
    ).toBe(0);

    await page.locator('button:has-text("Save & Sync")').click();
    await see(page, 'Bank account connected successfully.');
    await see(page, 'Wise');
    await see(page, '2 accounts');
    await see(page, 'Active');

    expect((await fresh(connection)).status).toBe('active');
    const wallets = await rows('accounts', {
        banking_connection_id: connection.id,
    });
    expect(wallets.map((wallet) => wallet.external_account_id).sort()).toEqual([
        '36875276:EUR',
        '36875276:USD',
    ]);

    // The first sync ran on the way out, so each wallet carries the balance the
    // faked Wise account reported: 19.81 EUR and 4.50 USD.
    const balances: Record<string, number> = {};

    for (const wallet of wallets) {
        balances[wallet.external_account_id] = (
            await row(
                'account_balances',
                { account_id: wallet.id },
                'balance_date desc',
            )
        ).balance;
    }
    expect(balances['36875276:EUR']).toBe(1981);
    expect(balances['36875276:USD']).toBe(450);
});

test('stops syncing one account of a connection and links it back', async ({
    page,
}) => {
    const user = await connectionsUser();
    const connection = await connectionsBankConnection(user);
    await connectionsAccount(user, connection, 'Sabadell Main', 'ext-manage-1');
    const second = await connectionsAccount(
        user,
        connection,
        'Sabadell Savings',
        'ext-manage-2',
    );

    // The bank still offers both accounts, which is what makes linking one back
    // possible: see `enableBanking` in support/journeys.ts.
    await loginAs(page, user);

    await page.goto(`/open-banking/connections/${connection.id}/accounts`);

    await see(page, 'Banco de Sabadell');
    await see(page, 'Sabadell Main');
    await see(page, 'Sabadell Savings');
    // The second card's menu; the first belongs to the account kept syncing.
    await page
        .locator(
            '[data-slot="card"]:has-text("Sabadell Savings") [data-slot="dropdown-menu-trigger"]',
        )
        .click();
    await page.getByText('Stop syncing', { exact: true }).first().click();
    await see(page, 'Stop syncing this account?');
    await page
        .locator('[role="alertdialog"] button:has-text("Stop syncing")')
        .click();
    await see(
        page,
        'Account is no longer syncing. It is now a manual account.',
    );

    expect((await fresh(second)).banking_connection_id).toBeNull();

    // Back through the bank's own list: the account it still offers is pointed
    // at the manual account that was just detached.
    await page.getByText('Load accounts', { exact: true }).first().click();
    await page
        .locator('[role="combobox"]:has-text("Select an account")')
        .click();
    await page.locator('[role="option"]:has-text("Sabadell Savings")').click();
    await see(page, 'Account synced. Transactions will be updated shortly.');

    await refresh(second);
    expect(second.banking_connection_id).toBe(connection.id);
    expect(second.external_account_id).toBe('ext-manage-2');
    expect(
        await count('accounts', { banking_connection_id: connection.id }),
    ).toBe(2);
});
