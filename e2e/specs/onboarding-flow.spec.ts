import {
    config,
    count,
    createAccount,
    createBank,
    createBankingConnection,
    createCategory,
    createTransaction,
    createUser,
    dontSee,
    expect,
    expectPath,
    expectQuery,
    hasActiveAiConsent,
    loginAs,
    now,
    refresh,
    ROOT,
    row,
    rows,
    see,
    setFeature,
    test,
    update,
} from '../support';

// =============================================================================
// Signup Tests
// =============================================================================
test('syncs user currency from first onboarding account after signup', async ({
    page,
}) => {
    await createBank({ name: 'Signup Test Bank' });

    await page.goto('/register?force=1');

    await see(page, 'Create an account');
    await page.locator('[name="name"]').fill('Currency Signup User');
    await page.locator('[name="email"]').fill('currency-signup@example.com');
    await page.locator('[name="password"]').fill('password123456');
    await page.locator('[name="password_confirmation"]').fill('password123456');
    await page.getByTestId('register-user-button').click();
    await expectPath(page, '/email/verify');

    const user = await row('users', { email: 'currency-signup@example.com' });

    expect(user.name).toBe('Currency Signup User');
    expect(user.currency_code).toBe('USD');

    await update(user, { email_verified_at: now() });

    await loginAs(page, await refresh(user));

    await page.goto('/onboarding?step=create-account');

    await expectPath(page, '/onboarding');
    await see(page, "Let's build the picture");
    await page.getByText('Add one myself', { exact: true }).first().click();
    await page.getByText('More options', { exact: true }).first().click();
    await page.locator('#display_name').fill('Euro Checking Account');
    await page.getByText('Select bank...', { exact: true }).first().click();
    await page.locator('[placeholder="Search bank..."]').fill('Signup');
    await page.getByText('Signup Test Bank', { exact: true }).first().click();
    await page.locator('button[name="type"]').click();
    await page.locator('[role="option"]:has-text("Checking")').click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator('[role="option"]:has-text("EUR")').click();
    await page.getByText('Add this account', { exact: true }).first().click();
    await see(page, 'Bring in your history');

    await refresh(user);
    const account = await row('accounts', { user_id: user.id });

    expect(user.currency_code).toBe('EUR');
    expect(account).not.toBeNull();
    expect(account.currency_code).toBe('EUR');
});

// =============================================================================
// Existing Account Flow Tests
// =============================================================================
test('allows continuing with existing accounts', async ({ page }) => {
    const user = await createUser({ onboarded_at: null });

    const bank = await createBank({ name: 'Existing Bank' });
    await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        type: 'checking',
        currency_code: 'EUR',
    });

    await loginAs(page, user);

    await page.goto('/onboarding?step=create-account');

    await see(page, "1 in. What's missing?");
    await see(page, 'Existing Bank');
    // The step ends when the user says it does, not when they add one thing
    await page
        .getByText("That's everything — continue", { exact: true })
        .first()
        .click();
    // Nothing to sync, so the syncing step hands straight over to the
    // reveal, which has no movements to reveal for this user.
    await see(page, 'You’re worth');
    // The reveal's own way past, for a reader with no month to read and a
    // hand-kept account to type one into: the step after it depends on
    // their plan, so what is asserted here is that the flow leaves the
    // reveal at all.
    await page
        .getByText('Continue without it', { exact: true })
        .first()
        .click();
    await dontSee(page, 'You’re worth');
});

test('returns to the accounts step when bank authorization fails during onboarding', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null });

    const bank = await createBank({ name: 'Connected Bank' });
    await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        type: 'checking',
        currency_code: 'EUR',
    });
    const connection = await createBankingConnection(
        {
            user_id: user.id,
            aspsp_name: 'Failing Bank',
            aspsp_country: 'ES',
            state_token: 'onboarding-failure-token',
        },
        'pending',
    );

    await loginAs(page, user);

    // The state token is what attributes the failure to this attempt: an error
    // the callback cannot resolve deletes nothing.
    await page.goto(
        '/open-banking/callback?error=access_denied&error_description=Authentication+failed&state=onboarding-failure-token',
    );

    // The accounts step opens on its failure screen, which names the bank that
    // refused and says what it did not leave behind — not on the hub listing.
    await expectPath(page, '/onboarding');
    await expectQuery(page, 'step', 'create-account');
    await see(page, 'Failing Bank didn’t let us in');
    await see(page, 'Nothing was created');
    await see(page, 'Nothing was charged');
    await dontSee(page, 'Find out where your money actually went');

    await refresh(connection);
    expect(connection.deleted_at !== null).toBe(true);
});

test('deep links straight to the connections step via ?step=create-account', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null });

    await loginAs(page, user);

    await page.goto('/onboarding?step=create-account');

    // Lands on the accounts hub, skipping the questions entirely.
    await see(page, "Let's build the picture");
    await see(page, 'Connect a bank');
    await see(page, 'Add one myself');
    await dontSee(page, 'Find out where your money actually went');
});

test('polls and shows a connection finalized in another browser', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null });

    await loginAs(page, user);

    // User sits on the connections step with no accounts yet.
    await page.goto('/onboarding?step=create-account');
    await see(page, "Let's build the picture");
    await dontSee(page, 'Polled Bank');

    // The bank flow is finalized elsewhere (iOS PWA -> Safari): an account is
    // created server-side without this browser doing anything.
    const bank = await createBank({ name: 'Polled Bank' });
    const connection = await createBankingConnection({ user_id: user.id });
    await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        banking_connection_id: connection.id,
        type: 'checking',
        currency_code: 'EUR',
    });

    // The 4s poll picks it up and the connection appears without a manual refresh.
    await see(page, "1 in. What's missing?");
    await see(page, 'Polled Bank');
});

// =============================================================================
// More Accounts Flow Tests
// =============================================================================
test('hides the connected plan price after connected setup is selected once', async ({
    page,
}) => {
    await config({ 'subscriptions.enabled': true });

    const user = await createUser({ onboarded_at: null });
    // The gate copy is A/B tested; out of the experiment it is the plain gate.
    await setFeature('OnboardingGateCopy', user, false);

    await loginAs(page, user);

    await page.goto('/onboarding?step=create-account');

    // The row no longer says a plan is chosen at the end, because it is not:
    // it names the price and leads to the gate, which is where the plan starts.
    await see(page, 'Standard plan, from');
    await see(page, '/month');
    await dontSee(page, "You'll choose a plan at the end of the onboarding.");
    await page.getByText('Connect a bank', { exact: true }).first().click();
    await see(page, 'Connecting a bank needs Standard');
    await page
        .getByText('Not now — I’ll add accounts by hand', { exact: true })
        .first()
        .click();
    await see(page, 'Add it yourself');
    await page.getByText('Back', { exact: true }).first().click();
    await see(page, "Let's build the picture");
    await dontSee(page, 'Standard plan, from');
    await dontSee(page, '/month');
});

test('creates a real estate account during onboarding by default', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null });

    await loginAs(page, user);

    await page.goto('/onboarding?step=create-account');

    await see(page, "Let's build the picture");
    await page.getByText('Add one myself', { exact: true }).first().click();
    await page.getByText('More options', { exact: true }).first().click();
    await page.locator('#display_name').fill('My Apartment');
    await page.locator('button[name="type"]').click();
    await page.locator('[role="option"]:has-text("Real Estate")').click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator('[role="option"]:has-text("EUR")').click();
    await page
        .getByText('Select property type', { exact: true })
        .first()
        .click();
    await page.locator('[role="option"]:has-text("Residential")').click();
    await page.getByText('Add this account', { exact: true }).first().click();
    await see(page, 'Set Account Balance');

    await refresh(user);

    const account = await row('accounts', { user_id: user.id });

    expect(account).not.toBeNull();
    expect(account.type).toBe('real_estate');
    expect(account.name).toBe('My Apartment');
    expect(account.currency_code).toBe('EUR');
    expect(account.bank_id).toBeNull();

    const detail = await row('real_estate_details', { account_id: account.id });
    expect(detail.property_type).toBe('residential');
});

/**
 * A mortgage is a balance and nothing else, and the form asks for that balance.
 * The step behind it asks for the same number again, which reads as the first
 * answer having gone nowhere — so it is skipped for anyone who already gave one.
 */
test('does not ask for a balance twice when the form already took one', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null });

    await loginAs(page, user);

    await page.goto('/onboarding?step=create-account');
    await see(page, "Let's build the picture");
    await page.getByText('Add one myself', { exact: true }).first().click();
    await page.getByText('More options', { exact: true }).first().click();
    await page.locator('#display_name').fill('Hipoteca');
    await page.locator('button[name="type"]').click();
    await page.locator('[role="option"]:has-text("Loan")').click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator('[role="option"]:has-text("EUR")').click();
    await page.locator('#balance').fill('120000');
    await page.getByText('Add this account', { exact: true }).first().click();
    await see(page, "What's missing?");
    await dontSee(page, 'Set Account Balance');

    expect(await count('accounts', { user_id: user.id })).toBe(1);
});

test('still asks for a balance when the form was left without one', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null });

    await loginAs(page, user);

    await page.goto('/onboarding?step=create-account');
    await page.getByText('Add one myself', { exact: true }).first().click();
    await page.getByText('More options', { exact: true }).first().click();
    await page.locator('#display_name').fill('Plan de pensiones');
    await page.locator('button[name="type"]').click();
    await page.locator('[role="option"]:has-text("Loan")').click();
    await page.locator('button[name="currency_code"]').click();
    await page.locator('[role="option"]:has-text("EUR")').click();
    await page.getByText('Add this account', { exact: true }).first().click();
    await see(page, 'Set Account Balance');
});

// =============================================================================
// Full End-to-End Flow Test
// =============================================================================
test('completes entire onboarding flow with account creation, transaction import, and ends on subscribe page', async ({
    page,
}) => {
    // Enable subscriptions so user ends on /subscribe after completing onboarding
    await config({ 'subscriptions.enabled': true });

    const user = await createUser({ onboarded_at: null, currency_code: 'EUR' });

    // Registration seeds these; the factory does not, and the categorize step
    // has nothing to offer without them.
    await createCategory({ user_id: user.id, name: 'Food' });

    await loginAs(page, user);

    await page.goto('/onboarding');

    await expectPath(page, '/onboarding');

    // Steps 1-5: the promise and the four questions
    await see(page, 'Find out where your money actually went');
    await page.getByText('Start', { exact: true }).first().click();
    await page
        .getByText('Understand where it all goes', { exact: true })
        .first()
        .click();
    await page.getByText('Continue', { exact: true }).first().click();
    await page.getByText('In my head', { exact: true }).first().click();
    await page.getByText('Continue', { exact: true }).first().click();
    await page.getByText('Lock in my guess', { exact: true }).first().click();
    await see(page, "Here's what happens next");
    await page.getByText("Let's go", { exact: true }).first().click();

    // Step 6: the accounts hub, empty. Take the by-hand route: the first account
    // opens on the short form, a checking account in the user's currency.
    await see(page, "Let's build the picture");
    await see(page, 'Connect a bank');
    await page.getByText('Add one myself', { exact: true }).first().click();
    await page.locator('#display_name').fill('My Checking Account');
    await page.getByText('Add this account', { exact: true }).first().click();

    // The import is screens of the flow now, and the only account that can take
    // a file is the one just created — so it opens straight on the file.
    await see(page, 'Bring in your history');
    await page
        .locator('input[type="file"]')
        .setInputFiles(`${ROOT}/e2e/assets/test-transactions.csv`);

    // The columns we guessed, for the user to disagree with.
    await see(page, 'Did we read it right?');
    await page.getByText("That's right", { exact: true }).first().click();

    // The preview, where nothing has been written yet.
    await see(page, '5 transactions');
    await page
        .getByText('Import 5 transactions', { exact: true })
        .first()
        .click();

    // The short form was left without a balance and the file has no balance
    // column, so the account would open the dashboard on zero: its balance is
    // asked now, and then it is back to the hub with the account in it.
    await see(page, 'Set Account Balance');
    await see(page, 'No file gave us its balance');
    await page.locator('#balance').fill('1500');
    await page.getByText('Save Balance', { exact: true }).first().click();

    await see(page, 'My Checking Account');
    await see(page, 'Usually missed');
    // One click, not two: the import step completes itself, so the hub is
    // already the screen by the time this runs.
    await page
        .getByText("That's everything — continue", { exact: true })
        .first()
        .click();

    // The reveal: five movements in one month is under the bar, so this user
    // gets the balances variant — with the offer to type last month in, since
    // the account is kept by hand. Declining it carries on.
    await see(page, 'You’re worth');
    await see(page, 'Add last month in round figures');
    await page
        .getByText('Continue without it', { exact: true })
        .first()
        .click();

    // AI Suggestions - the AI cannot be switched on without a plan, so this
    // user meets the gate rather than the consent prompt. Decline it and the
    // flow carries on unpaid, which is the whole point of the way past it.
    await see(page, 'AI sorting needs Standard');
    await page
        .getByText('I’ll sort them myself', { exact: true })
        .first()
        .click();

    // Teach us - the movements the rules could not place. Skipping is no longer
    // a way through the step: the minimum has to be filed for real.
    await see(page, 'Teach us your habits');
    await see(page, 'File 5 transactions to carry on');

    // The rules hint opens over the category list after the first one, and
    // holds it disabled until it is acknowledged.
    // The row, not the "Food" heading of its group.
    await page.locator('[cmdk-item][data-value="Food"]').click();
    await page.getByText('Got it', { exact: true }).first().click();

    for (const filed of [1, 2, 3, 4]) {
        await page.locator('[cmdk-item][data-value="Food"]').click();

        // The counter is what proves the movement was filed before the next click.
        if (filed < 4) {
            await see(page, `${filed + 1}/5`);
        }
    }

    await see(page, 'That’s enough to continue');
    await page.getByText('Continue', { exact: true }).first().click();

    // Step 10 has no month to build a target on for this user — five movements
    // never got revealed — so it says so rather than invent a number. It is
    // still a screen: step 5 promised them a target, and vanishing between the
    // step before and the step after would read as one that broke.
    await see(page, 'Your target can wait');
    await page.getByText('Continue', { exact: true }).first().click();

    await see(page, 'Your dashboard isn’t empty');
    await dontSee(page, 'spending limit');
    await page.getByText('Open my dashboard', { exact: true }).first().click();

    // Since SUBSCRIPTIONS_ENABLED is true, user should end on /subscribe
    await expectPath(page, '/subscribe');

    // === Database Assertions ===
    await refresh(user);

    // User should be marked as onboarded
    expect(user.onboarded_at).not.toBeNull();

    // User currency_code should match the first account's currency
    expect(user.currency_code).toBe('EUR');

    // The questions asked on the way in are kept, guess included
    expect(user.onboarding_answers).toMatchObject({
        goal: 'understand',
        today: 'head',
        spending_guess: 120000,
    });

    // Account should exist with correct properties
    const account = await row('accounts', { user_id: user.id });
    expect(account).not.toBeNull();
    expect(account.type).toBe('checking');
    expect(account.currency_code).toBe('EUR');
    expect(account.name).toBe('My Checking Account');

    // Transactions should be imported in the correct account
    const transactions = await rows('transactions', {
        user_id: user.id,
        account_id: account.id,
    });
    expect(transactions).toHaveLength(5);
    expect(transactions.every((row) => row.currency_code === 'EUR')).toBe(true);
});

// =============================================================================
// AI Suggestions Consent Tests
// =============================================================================
test('activates AI directly without a consent prompt when a bank is connected', async ({
    page,
}) => {
    await config({ 'subscriptions.enabled': true });

    const user = await createUser({ onboarded_at: null }, 'subscribed');

    const bank = await createBank({ name: 'Connected AI Bank' });
    const connection = await createBankingConnection({ user_id: user.id });
    await createAccount({
        user_id: user.id,
        bank_id: bank.id,
        banking_connection_id: connection.id,
        type: 'checking',
        currency_code: 'EUR',
    });

    await loginAs(page, user);

    await page.goto('/onboarding?step=ai-suggestions');

    // A bank cannot be linked without paying for it first, so this user has a
    // plan: the consent prompt is skipped and AI is turned on for them. With no
    // transactions yet the run stops at the "need more data" screen instead of
    // calling the AI.
    await see(page, 'Not enough to learn from yet');
    await dontSee(page, 'Let AI draft your rules?');
    await dontSee(page, 'Turn it on');

    expect(await hasActiveAiConsent(user)).toBe(true);
});

test('asks for consent before activating AI when the plan was bought without a bank', async ({
    page,
}) => {
    await config({ 'subscriptions.enabled': true });
    await config({ 'ai_suggestions.eligibility_min_transactions': 3 });

    // Paid, but with nothing connected — the bank gate's checkout came back and
    // the authorization never happened, or the plan was bought from the paywall.
    // Nothing has taken their consent yet, so the prompt is still theirs to answer.
    const user = await createUser({ onboarded_at: null }, 'subscribed');
    const account = await createAccount({ user_id: user.id });
    await createTransaction.many(3, () => ({
        user_id: user.id,
        account_id: account.id,
    }));

    await loginAs(page, user);

    expect(await hasActiveAiConsent(user)).toBe(false);

    await page.goto('/onboarding?step=ai-suggestions');

    await see(page, 'Let AI draft your rules?');
    await see(page, 'Without this you file');
    await see(page, 'Turn it on');

    // Nothing is activated until they explicitly accept.
    expect(await hasActiveAiConsent(user)).toBe(false);
});

test('does not ask for AI consent when there is too little for it to read', async ({
    page,
}) => {
    await config({ 'subscriptions.enabled': true });

    const user = await createUser({ onboarded_at: null }, 'subscribed');

    await loginAs(page, user);

    await page.goto('/onboarding?step=ai-suggestions');
    await see(page, 'Not enough to learn from yet');
    await dontSee(page, 'Let AI draft your rules?');

    expect(await hasActiveAiConsent(user)).toBe(false);
});

// =============================================================================
// Subscribe Page Free Plan Tests
// =============================================================================
test('forces a plan choice on subscribe when a bank is connected', async ({
    page,
}) => {
    await config({ 'subscriptions.enabled': true });

    const user = await createUser({}, 'onboarded');
    await createBankingConnection({ user_id: user.id });

    await loginAs(page, user);

    await page.goto('/subscribe');

    // A connected bank is what the free plan would have to cut, so that door
    // waits out the delay after onboarding. Until then there is a plan to buy
    // and a way to ask for help, and nothing else.
    await expectPath(page, '/subscribe');
    await see(page, 'Start Standard');
    await see(page, 'Need help?');
    await dontSee(page, 'Carry on free');
    await dontSee(page, 'Stay on the free plan');
});
