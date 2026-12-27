import {
    ANIMATIONS_SETTLED,
    config,
    createAccount,
    createBankingConnection,
    createTransaction,
    createUser,
    expectScript,
    loginAs,
    now,
    type Row,
    screenshot,
    see,
    setFeature,
    test,
    update,
} from '../support';

/**
 * The three screens of the money path that ask for a decision, at phone width.
 *
 * Every one of them is read rather than asserted into existence: what a
 * checkout screen says about the charge, and what the AI disclosure says leaves
 * the account, is the whole of what makes grouping the consent with the
 * purchase honest — so it is looked at, not just counted.
 *
 * The paywall itself is opened by authenticated-pages-smoke.spec.ts and its soft and
 * former-subscriber gates are pinned in paywall.test.tsx.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': true });

    // The plain gate, not one of the `OnboardingGateCopy` arms: an arm is drawn
    // from the user id, and a screenshot must not change with it.
    await setFeature('OnboardingGateCopy', null, false);
});

async function gateUser(): Promise<Row> {
    return await createUser(
        {
            email_verified_at: now(),
            currency_code: 'EUR',
            format_locale: 'en-US',
            onboarding_answers: { goal: 'keep-more', spending_guess: 120000 },
        },
        'notOnboarded',
    );
}

/** Enough movements for the AI gate to have a number to argue with. */
async function gateHistory(user: Row, count: number = 903): Promise<Row> {
    const account = await createAccount({
        user_id: user.id,
        name: 'Cuenta Nómina',
        type: 'checking',
        currency_code: 'EUR',
    });

    await createTransaction.many(count, (index) => ({
        user_id: user.id,
        account_id: account.id,
        category_id: null,
        currency_code: 'EUR',
        transaction_date: now().subDays(20),
        creditor_name: `COMERCIO ${String(index % 40).padStart(3, '0')}`,
        amount: -2200,
    }));

    return account;
}

test('captures the gate in front of the bank picker', async ({ page }) => {
    const user = await gateUser();

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, 'Connect a bank');
    await page.getByText('Connect a bank', { exact: true }).first().click();
    await see(page, 'Connecting a bank needs Standard');
    await see(page, 'Everything you’ve done so far stays free');
    await see(page, '€53.94');
    await see(page, '€8.99');
    // The disclosure that earns the right to switch the AI on with the plan.
    await see(page, 'Automatic sorting comes on with it');
    await see(page, 'never your balance, your name or your account number');
    await see(page, 'Start Standard — free for 14 days');
    await see(page, 'Not now — I’ll add accounts by hand');
    await see(
        page,
        'Free for 14 days. Cancel before then and you are not charged.',
    );
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'gate-bank');
});

/**
 * Step 8, for the user who came the manual way. Anyone who connected a bank
 * paid at the other gate and never sees this one.
 */
test('captures the gate in front of the AI', async ({ page }) => {
    const user = await gateUser();
    await gateHistory(user);

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=ai-suggestions');
    await see(page, 'AI sorting needs Standard');
    await see(page, 'It reads all 903 transactions');
    await see(page, 'What leaves your account');
    await see(page, 'never your balance, your name or your account number');
    await see(page, 'Or keep sorting by hand');
    await see(page, 'I’ll sort them myself');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'gate-ai');
});

/**
 * The one irreversible thing the paywall offers, and the only screen in this
 * set that is not selling anything.
 */
test('captures the free plan confirmation, with the banks named', async ({
    page,
}) => {
    const user = await createUser(
        {
            format_locale: 'en-US',
            paywall_seen_at: now(),
            onboarded_at: now().subMonths(2),
        },
        'onboarded',
    );

    const account = await gateHistory(user, 903);
    const connection = await createBankingConnection({
        user_id: user.id,
        aspsp_name: 'BBVA',
    });
    await update(account, { banking_connection_id: connection.id });

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/subscribe/free-plan');
    await see(page, 'This disconnects your banks');
    await see(page, 'cuts your BBVA connections');
    await see(page, 'You keep');
    await see(page, '903 transactions, categories, rules, budgets');
    await see(page, 'You lose');
    await see(page, 'Nothing is deleted.');
    await see(page, 'Disconnect and continue free');
    await see(page, 'Keep my banks');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'free-plan-confirm');
});
