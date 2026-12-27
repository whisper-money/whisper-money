import {
    ANIMATIONS_SETTLED,
    createAccount,
    createAutomationRule,
    createBankingConnection,
    createBudget,
    createBudgetPeriod,
    createTransaction,
    createUser,
    expectScript,
    loginAs,
    now,
    type Row,
    rows,
    screenshot,
    see,
    test,
    update,
} from '../support';

/**
 * The screen that closes the onboarding, at phone width.
 *
 * Step 11 is a list built from what the user actually has, so this walks the
 * user who did all of it up to it: the one end-to-end check that the summary
 * endpoint and the screen agree. The lines a smaller user must not be shown are
 * pinned in step-complete.test.tsx, and the figures behind them in
 * rust/tests.
 */
async function closeUser(): Promise<Row> {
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

async function closeAccount(
    user: Row,
    name: string,
    connected: boolean = false,
): Promise<Row> {
    return await createAccount({
        user_id: user.id,
        name: name,
        type: 'checking',
        currency_code: 'EUR',
        banking_connection_id: connected
            ? (
                  await createBankingConnection({
                      user_id: user.id,
                      aspsp_name: 'BBVA',
                  })
              ).id
            : null,
    });
}

/** The five charges that never change, in each of the last three months: €210. */
async function closeSubscriptions(account: Row): Promise<void> {
    const charges: [string, number][] = [
        ['NETFLIX', 1290],
        ['SPOTIFY', 1099],
        ['GYM BOX', 3900],
        ['MOVISTAR', 5990],
        ['SEGURO SALUD', 8721],
    ];

    for (const [index, [merchant, amount]] of charges.entries()) {
        for (const back of [1, 2, 3]) {
            await createTransaction({
                user_id: account.user_id,
                account_id: account.id,
                category_id: null,
                creditor_name: merchant,
                amount: -amount,
                currency_code: 'EUR',
                transaction_date: now()
                    .startOfMonth()
                    .subMonths(back)
                    .addDays(index + 1),
            });
        }
    }
}

/**
 * The rest of the year: 74 movements a month, each month's merchants its own so
 * nothing but the subscriptions above reads as a repeat charge. Last month adds
 * up to €1,847 once the subscriptions are counted in, which is the number the
 * reveal answered the guess with and the number the target is built on.
 */
async function closeYear(account: Row, months: number = 12): Promise<void> {
    for (let back = 1; back <= months; back++) {
        await createTransaction.many(74, (index) => ({
            user_id: account.user_id,
            account_id: account.id,
            category_id: null,
            currency_code: 'EUR',
            transaction_date: now().startOfMonth().subMonths(back).addDays(5),
            creditor_name: `COMERCIO ${String(back).padStart(2, '0')}-${String(index + 1).padStart(3, '0')}`,
            amount: index === 0 ? -3100 : -2200,
        }));
    }
}

test('closes on everything the user who did all of it has', async ({
    page,
}) => {
    const user = await closeUser();
    const account = await closeAccount(user, 'Cuenta Nómina', true);
    await closeSubscriptions(account);
    await closeYear(account);

    for (const name of ['Tarjeta', 'Ahorro', 'Compartida']) {
        await closeAccount(user, name, true);
    }

    // The closing screen counts the rules that filed something, so each of
    // the 28 has filed one of the year's movements.
    const rules = await createAutomationRule.many(28, () => ({
        user_id: user.id,
    }));
    const movements = await rows('transactions', { user_id: user.id });

    for (const [index, rule] of rules.entries()) {
        await update(movements[index], { categorized_by_rule_id: rule.id });
    }

    await update(user, {
        onboarding_answers: { ...user.onboarding_answers, target: 20000 },
    });
    // The budget the target became: €1,847 spent, less the €200 target.
    const budget = await createBudget(
        { user_id: user.id, name: 'Monthly spending' },
        'monthly',
        'catchAll',
    );
    await createBudgetPeriod({
        budget_id: budget.id,
        allocated_amount: 164700,
    });

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=complete');
    await see(page, 'Your dashboard isn’t empty');
    await see(page, '12 months of history');
    await see(page, '903 transactions, 28 rules filing them');
    await see(page, '4 accounts, syncing daily');
    await see(page, 'Everything new sorted from now on');
    await see(page, 'A €1,647 monthly spending limit');
    await see(page, 'You came in guessing');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'ready-full');
});
