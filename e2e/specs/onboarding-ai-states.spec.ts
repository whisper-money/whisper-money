import {
    ANIMATIONS_SETTLED,
    createAccount,
    createCategory,
    createRuleSuggestion,
    createSuggestionRun,
    createTransaction,
    createUser,
    expectScript,
    loginAs,
    now,
    recordAiConsent,
    type Row,
    screenshot,
    see,
    test,
} from '../support';

/**
 * Step 8 at phone width, in the states that need the server behind them, plus
 * the step that follows it.
 *
 * A run that died, a year with no repeat merchant and a revoked consent are
 * pinned in step-ai-suggestions-states.test.tsx, which renders them without a
 * browser.
 */
async function aiUser(): Promise<Row> {
    return await createUser(
        {
            email_verified_at: now(),
            currency_code: 'EUR',
            format_locale: 'en-US',
        },
        'notOnboarded',
    );
}

async function aiAccount(user: Row): Promise<Row> {
    return await createAccount({
        user_id: user.id,
        name: 'Cuenta Nómina',
        type: 'checking',
        currency_code: 'EUR',
    });
}

/** The same merchant, over and over, which is what a rule is made of. */
async function merchant(
    account: Row,
    name: string,
    times: number,
    amount: number,
): Promise<void> {
    await createTransaction.many(times, (index) => ({
        user_id: account.user_id,
        account_id: account.id,
        category_id: null,
        creditor_name: name,
        amount: -amount,
        currency_code: 'EUR',
        transaction_date: now().subDays(30),
        description: `${name} ${String(index + 1).padStart(4, '0')}`,
    }));
}

/** The long tail: one movement each, no pattern to find in any of them. */
async function oneOffs(account: Row, count: number): Promise<void> {
    await createTransaction.many(count, (index) => ({
        user_id: account.user_id,
        account_id: account.id,
        category_id: null,
        currency_code: 'EUR',
        transaction_date: now().subDays(60),
        description: `COMERCIO ${String(index + 1).padStart(3, '0')}`,
        creditor_name: `COMERCIO ${String(index + 1).padStart(3, '0')}`,
        amount: -1000 - index,
    }));
}

/** A year of movements that adds up to 903, four merchants of which repeat. */
async function aYearOfMovements(account: Row): Promise<void> {
    await merchant(account, 'MERCADONA', 84, 6200);
    await merchant(account, 'GLOVO', 31, 2220);
    await merchant(account, 'AMAZON', 47, 2380);
    await merchant(account, 'NETFLIX', 12, 1290);
    await oneOffs(account, 729);
}

test('captures the run counting merchants out loud', async ({ page }) => {
    const user = await aiUser();
    await recordAiConsent(user);
    await aYearOfMovements(await aiAccount(user));

    // A run that is still going: the client polls it and shows what it has
    // reached, which is the whole point of the screen.
    await createSuggestionRun({
        user_id: user.id,
        status: 'processing',
        merchants_considered: 147,
        suggestions_count: 23,
    });

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=ai-suggestions');
    await see(page, 'Reading your merchants');
    await see(page, '903 transactions');
    await see(page, 'Merchants found');
    await see(page, '147');
    await see(page, 'Rules drafted');
    await see(
        page,
        'Up to a couple of minutes. You can leave this screen — it keeps going without you.',
    );
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'ai-generating');
});

test('captures the rules the run came back with', async ({ page }) => {
    const user = await aiUser();
    await recordAiConsent(user);
    const account = await aiAccount(user);
    await aYearOfMovements(account);

    const groceries = await createCategory({
        user_id: user.id,
        name: 'Groceries',
        type: 'expense',
    });
    const eatingOut = await createCategory({
        user_id: user.id,
        name: 'Eating out',
        type: 'expense',
    });
    const shopping = await createCategory({
        user_id: user.id,
        name: 'Shopping',
        type: 'expense',
    });
    const subscriptions = await createCategory({
        user_id: user.id,
        name: 'Subscriptions',
        type: 'expense',
    });

    const run = await createSuggestionRun({
        user_id: user.id,
        status: 'completed',
        merchants_considered: 147,
        suggestions_count: 4,
    });

    // AMAZON comes back under the auto-select bar: shown, but left unticked for
    // the user to opt into, which is the row the design calls "we're less sure".
    const rules = [
        ['MERCADONA', groceries.id, 0.97],
        ['GLOVO', eatingOut.id, 0.93],
        ['NETFLIX', subscriptions.id, 0.91],
        ['AMAZON', shopping.id, 0.45],
    ];

    for (const [token, categoryId, confidence] of rules) {
        await createRuleSuggestion({
            suggestion_run_id: run.id,
            match_field: 'creditor_name',
            match_operator: 'equals',
            match_token: token.toLowerCase(),
            group_key: token.toLowerCase(),
            proposed_category_id: categoryId,
            confidence: confidence,
            sample_descriptions: [`${token} 0001`],
        });
    }

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=ai-suggestions');
    await see(page, 'ready when you are');
    await see(page, 'Groceries');
    await see(page, 'Any of them can be undone from the transaction itself.');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'ai-review');
});

test('captures what a short file gets instead', async ({ page }) => {
    const user = await aiUser();
    await recordAiConsent(user);
    await oneOffs(await aiAccount(user), 31);

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=ai-suggestions');
    await see(page, 'Not enough to learn from yet');
    await see(page, 'You have 31 transactions');
    await see(page, 'Bring more history');
    await see(page, 'Add more history first');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'ai-not-eligible');
});

test('captures the movements the rules could not place', async ({ page }) => {
    const user = await aiUser();
    const account = await aiAccount(user);

    await merchant(account, 'GLOVO ES BARCELONA', 6, 2480);
    await oneOffs(account, 20);

    await createCategory({
        user_id: user.id,
        name: 'Eating out',
        type: 'expense',
    });
    await createCategory({
        user_id: user.id,
        name: 'Groceries',
        type: 'expense',
    });
    await createCategory({
        user_id: user.id,
        name: 'Transport',
        type: 'expense',
    });

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=categorize-transactions');
    await see(page, 'Teach us your habits');
    await see(page, 'File 5 transactions to carry on');
    await see(page, 'Not sure about one? Skip it and we’ll bring you another.');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'teach-us');
});
