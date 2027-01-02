import {
    config,
    count,
    createAccount,
    createBankingConnection,
    createCategory,
    createRuleSuggestion,
    createSuggestionRun,
    createTransaction,
    createUser,
    dontSee,
    expect,
    loginAs,
    Moment,
    notNull,
    now,
    recordAiConsent,
    refresh,
    type Row,
    row,
    rows,
    see,
    test,
    update,
} from '../support';

/**
 * The onboarding steps that are only ever looked at, pressed for real.
 *
 * The flow is the most-visited part of the browser suite, but several of its
 * screens are covered by tests that assert what is written on them and then
 * leave: nobody accepts an AI rule, nobody sets a target, nobody files a
 * movement and checks it landed. These walk those steps the way a user does and
 * assert the database afterwards, which is the half a screenshot cannot prove.
 */
test.beforeEach(async () => {
    // The paywall and the gates in front of these steps have their own tests;
    // what is being exercised here is the step behind them.
    await config({ 'subscriptions.enabled': false });
});

/** Somebody mid-onboarding, reading English and paying in euros. */
async function onboardingStepUser(answers: Row = {}): Promise<Row> {
    return await createUser(
        {
            email_verified_at: now(),
            currency_code: 'EUR',
            format_locale: 'en-US',
            onboarding_answers: answers,
        },
        'notOnboarded',
    );
}

/** A current account, which is the only kind these steps read. */
async function onboardingStepAccount(
    user: Row,
    connection: Row | null = null,
): Promise<Row> {
    return await createAccount({
        user_id: user.id,
        name: 'Cuenta Nómina',
        type: 'checking',
        currency_code: 'EUR',
        banking_connection_id: connection?.id,
    });
}

/** The same merchant, over and over, which is what a rule is made of. */
async function onboardingStepCharges(
    account: Row,
    merchant: string,
    times: number,
    amount: number,
    date: Moment | null = null,
): Promise<void> {
    await createTransaction.many(times, () => ({
        user_id: account.user_id,
        account_id: account.id,
        category_id: null,
        creditor_name: merchant,
        amount: -amount,
        currency_code: 'EUR',
        transaction_date: date ?? now().subDays(20),
    }));
}

/** A run that came back, with one card per category it wants to file into. */
async function onboardingStepSuggestions(
    user: Row,
    rules: [
        token: string,
        categoryId: string,
        confidence: number,
        operator: string,
    ][],
): Promise<Row> {
    const run = await createSuggestionRun({
        user_id: user.id,
        status: 'completed',
        merchants_considered: rules.length,
        suggestions_count: rules.length,
    });

    for (const [token, categoryId, confidence, operator] of rules) {
        await createRuleSuggestion({
            suggestion_run_id: run.id,
            match_field: 'creditor_name',
            match_operator: operator,
            match_token: token,
            group_key: token,
            proposed_category_id: categoryId,
            confidence: confidence,
            sample_descriptions: [`${token.toUpperCase()} 0001`],
        });
    }

    return run;
}

/** How many of a merchant's movements ended up with a category on them. */
async function onboardingStepFiled(
    user: Row,
    merchant: string,
): Promise<number> {
    return await count('transactions', {
        user_id: user.id,
        creditor_name: merchant,
        category_id: notNull,
    });
}

// =============================================================================
// Step 8: the AI suggestions nobody had ever pressed a button on
// =============================================================================
/**
 * The screen's whole purpose is that the rules are the user's to refuse, and
 * until now every test of it stopped at reading the list.
 */
test('creates only the rules the user kept and files the movements behind them', async ({
    page,
}) => {
    const user = await onboardingStepUser();
    const account = await onboardingStepAccount(user);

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

    // Distinct counts, so the cards are ordered by something stable.
    await onboardingStepCharges(account, 'MERCADONA', 18, 6200);
    await onboardingStepCharges(account, 'GLOVO', 14, 2220);
    await onboardingStepCharges(account, 'AMAZON', 12, 2380);

    await recordAiConsent(user);

    await onboardingStepSuggestions(user, [
        ['mercadona', groceries.id, 0.95, 'equals'],
        ['glovo', eatingOut.id, 0.92, 'equals'],
        ['amazon', shopping.id, 0.45, 'equals'],
    ]);

    await loginAs(page, user);

    await page.goto('/onboarding?step=ai-suggestions');

    await see(page, '3 rules, ready when you are');
    await see(page, 'Groceries');
    await see(page, 'Eating out');
    await see(page, 'Shopping');
    // Two of the three came back confident enough to be pre-ticked.
    await see(page, 'Apply 2 rules');
    // Refuse the one that was ticked for them...
    await page
        .locator(`[data-testid="suggestion-toggle-cat:${eatingOut.id}"]`)
        .click();
    await see(page, 'Apply 1 rule');
    // ...and opt into the one the run was unsure about.
    await page
        .locator(`[data-testid="suggestion-toggle-cat:${shopping.id}"]`)
        .click();
    await see(page, 'Apply 2 rules');
    await page.getByText('Apply 2 rules', { exact: true }).first().click();
    await see(page, 'Your rules are live');
    await see(page, 'We created 2 rules and filed 30 transactions');

    const rules = await rows('automation_rules', { user_id: user.id });

    expect(rules).toHaveLength(2);
    expect(rules.map((row: Row) => row.action_category_id)).toContain(
        groceries.id,
    );
    expect(rules.map((row: Row) => row.action_category_id)).toContain(
        shopping.id,
    );
    expect(rules.map((row: Row) => row.action_category_id)).not.toContain(
        eatingOut.id,
    );

    // The rules ran over the import there and then, and the merchant that was
    // unticked is untouched by both of them.
    expect(await onboardingStepFiled(user, 'MERCADONA')).toBe(18);
    expect(await onboardingStepFiled(user, 'AMAZON')).toBe(12);
    expect(await onboardingStepFiled(user, 'GLOVO')).toBe(0);
});

/**
 * A token the run drew too wide, narrowed by hand before it is created. The
 * card's own count is what tells the user what they just changed, so it is also
 * what the test waits on.
 */
test('applies a rule the user narrowed by hand', async ({ page }) => {
    const user = await onboardingStepUser();
    const account = await onboardingStepAccount(user);

    const groceries = await createCategory({
        user_id: user.id,
        name: 'Groceries',
        type: 'expense',
    });

    await onboardingStepCharges(account, 'MERCADONA', 18, 6200);
    await onboardingStepCharges(account, 'MERCADONA EXPRESS', 12, 1850);
    // Enough movements behind them to clear the eligibility bar.
    await onboardingStepCharges(account, 'REPSOL', 14, 5400);

    await recordAiConsent(user);

    await onboardingStepSuggestions(user, [
        ['mercadona', groceries.id, 0.95, 'contains'],
    ]);

    await loginAs(page, user);

    await page.goto('/onboarding?step=ai-suggestions');

    await see(page, '1 rule, ready when you are');
    // As drafted it would take both shops at once.
    await see(page, '30 transactions');
    // The card opens on its own summary row, which is the only one here.
    await page.locator('button[aria-expanded="false"]').click();
    await see(page, 'If the transaction matches any of');
    await page.locator('[aria-label="Match text"]').fill('mercadona express');
    // The count is recomputed against the edited token, which is the only
    // thing telling the user what the rule now covers.
    await see(page, '12 transactions');
    await page.getByText('Apply 1 rule', { exact: true }).first().click();
    await see(page, 'Your rules are live');
    await see(page, 'We created 1 rule and filed 12 transactions');

    const rule = await row('automation_rules', { user_id: user.id });

    expect(rule.title).toBe('Mercadona Express → Groceries');
    expect(rule.action_category_id).toBe(groceries.id);
    expect(await onboardingStepFiled(user, 'MERCADONA EXPRESS')).toBe(12);
    expect(await onboardingStepFiled(user, 'MERCADONA')).toBe(0);
});

// =============================================================================
// Step 9: filing movements by hand
// =============================================================================
/**
 * The step gates on movements actually filed, and skipping sends one to the
 * back of the queue rather than out of it — that is what stops a user from
 * skipping their way past the gate with nothing categorized.
 */
test('files the minimum by hand and keeps a skipped movement waiting', async ({
    page,
}) => {
    const user = await onboardingStepUser();
    const account = await onboardingStepAccount(user);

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

    // Six movements, newest first, so the queue order is the order below. They
    // all sit inside last month, so a run on the 2nd of a month reads the same
    // month as a run on the 28th — and the step after this one has a month to
    // build its target on either way.
    const descriptions = [
        'Weekly groceries 42.10',
        'Coffee and a croissant 3.80',
        'Monthly travel pass 54.00',
        'Bookshop on the corner 18.95',
        'Pharmacy round the corner 9.40',
        'Hardware shop shelves 27.60',
    ];

    const lastMonth = now().startOfMonth().subMonth();

    for (const [index, description] of descriptions.entries()) {
        await createTransaction({
            user_id: user.id,
            account_id: account.id,
            category_id: null,
            description: description,
            creditor_name: null,
            amount: -2200,
            currency_code: 'EUR',
            transaction_date: lastMonth.addDays(20 - index),
        });
    }

    await loginAs(page, user);

    await page.goto('/onboarding?step=categorize-transactions');

    await see(page, 'Teach us your habits');
    await see(page, 'File 5 transactions to carry on');
    await see(page, descriptions[0]);
    // Skipped, not dismissed: it goes to the back and the next one arrives.
    // The button carries its keyboard hint, so it is matched on the element
    // rather than on an exact label.
    await page.locator('button:has-text("Skip")').click();
    await see(page, descriptions[1]);
    // The list takes input again only once the card behind it has settled,
    // so this is what says the step is ready for the next answer.
    await expect(
        page.locator('[placeholder="Search categories..."]'),
    ).toBeEnabled();

    for (const position of [1, 2, 3, 4, 5]) {
        await page.getByText('Groceries', { exact: true }).first().click();

        if (position === 1) {
            // The rules hint opens over the list after the first one and holds
            // it disabled until it is acknowledged.
            await see(page, 'Got it');
            await page.getByText('Got it', { exact: true }).first().click();
        }

        // The movement behind the one just filed, which only arrives once the
        // card has swapped over. The fifth is the skipped one, come back round.
        await see(page, descriptions[(position + 1) % 6]);
        await expect(
            page.locator('[placeholder="Search categories..."]'),
        ).toBeEnabled();
    }

    await see(page, 'That’s enough to continue');
    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'Your first target');

    const filed = (
        await rows('transactions', { user_id: user.id, category_id: notNull })
    ).map((row) => row.description);

    expect(filed).toHaveLength(5);
    expect(filed).not.toContain(descriptions[0]);
    expect(
        (await row('transactions', { user_id: user.id, category_id: null }))
            .description,
    ).toBe(descriptions[0]);
});

/**
 * "Create rule" on the confirmation did nothing in this step. Saving the rule
 * and applying it both change the queue under the user's feet, so this walks on
 * to the end: nothing skipped, nothing asked twice, and the way out still open.
 */
test('creates a rule from the confirmation midway and carries on with the step', async ({
    page,
}) => {
    const user = await onboardingStepUser();
    const account = await onboardingStepAccount(user);

    const leisure = await createCategory({
        user_id: user.id,
        name: 'Leisure',
        type: 'expense',
    });

    // Newest first. The rule made from the first one files the other two.
    const descriptions = [
        'STREAMBOX',
        'Weekly groceries',
        'STREAMBOX',
        'Travel pass',
        'STREAMBOX',
        'Bookshop',
        'Pharmacy',
    ];
    const lastMonth = now().startOfMonth().subMonth();

    for (const [index, description] of descriptions.entries()) {
        await createTransaction({
            user_id: user.id,
            account_id: account.id,
            category_id: null,
            description: description,
            creditor_name: null,
            amount: -1299,
            currency_code: 'EUR',
            transaction_date: lastMonth.addDays(20 - index),
        });
    }

    await loginAs(page, user);
    await page.goto('/onboarding?step=categorize-transactions');
    await see(page, 'File 5 transactions to carry on');

    const search = page.locator('[placeholder="Search categories..."]');
    const category = page.getByRole('option', { name: 'Leisure' });

    await category.click();
    // The hint is up by now, and the button answers all the same.
    await see(page, 'Got it');
    await page.getByRole('button', { name: 'Create rule' }).click();

    const dialog = page.getByRole('dialog');

    await dialog.getByText('Create a new rule').click();
    await dialog.locator('[data-testid="submit-automation-rule"]').click();
    await dialog.getByText('Review matches').click();
    await dialog.getByText('Apply to 2 transaction(s)').click();
    await expect(dialog).toHaveCount(0);

    expect(
        (await row('automation_rules', { user_id: user.id }))
            .action_category_id,
    ).toBe(leisure.id);

    for (const description of [
        'Weekly groceries',
        'Travel pass',
        'Bookshop',
        'Pharmacy',
    ]) {
        await see(page, description);
        await expect(search).toBeEnabled();
        await category.click();
    }

    await see(page, 'That’s enough to continue');
    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'Your first target');

    expect(
        await count('transactions', { user_id: user.id, category_id: null }),
    ).toBe(0);
});

// =============================================================================
// Step 10: the first target, and the screen that reads it back
// =============================================================================
/**
 * The target is the one number the user chooses rather than hands over, and the
 * only proof it was kept is the budget behind it and the line on the screen
 * after it.
 */
test('stores the target the stepper landed on and closes with it', async ({
    page,
}) => {
    const user = await onboardingStepUser({
        goal: 'understand',
        spending_guess: 130000,
    });
    const account = await onboardingStepAccount(user);

    // A month that comes to €1,000 across six movements, which is over the
    // minimum a month needs before it is read back at all.
    const lastMonth = now().startOfMonth().subMonth();

    for (const [index, amount] of [
        20000, 20000, 20000, 20000, 10000, 10000,
    ].entries()) {
        await createTransaction({
            user_id: user.id,
            account_id: account.id,
            category_id: null,
            creditor_name: `COMERCIO ${String(index + 1).padStart(2, '0')}`,
            amount: -amount,
            currency_code: 'EUR',
            transaction_date: lastMonth.addDays(index + 1),
        });
    }

    await loginAs(page, user);

    await page.goto('/onboarding?step=target');

    await see(page, 'Your first target');
    // Built on the month that was read, against the month they guessed.
    await see(page, '€1,000');
    await see(page, '€1,300');
    // The stepper opens on a tenth of the month, and names the limit it
    // leaves: €1,000 less €100.
    await see(page, 'Monthly spending limit');
    await see(page, '€900');
    await page.locator('[aria-label="Raise the target"]').click();
    await see(page, '150');
    await see(page, '€850');
    await page.getByText('Set my target', { exact: true }).first().click();
    await see(page, 'Your dashboard isn’t empty');
    await see(page, 'A €850 monthly spending limit');

    const budget = await row('budgets', { user_id: user.id });

    expect((await refresh(user)).onboarding_answers).toMatchObject({
        target: 15000,
    });
    expect(budget.is_catch_all).toBe(1);
    const period = await row('budget_periods', {
        budget_id: budget.id,
        start_date: now().startOfMonth().toDateString(),
    });
    expect(period.allocated_amount).toBe(85000);
});

/**
 * Signup guesses the currency from the browser and falls back to dollars, so
 * the guess step is where a user it guessed wrong for puts it right — and the
 * guess they lock in has to be in the currency they picked, not the old one.
 */
test('switches the currency the guess is made in and keeps both', async ({
    page,
}) => {
    const user = await onboardingStepUser({
        goal: 'understand',
        spending_guess: 120000,
    });

    await loginAs(page, user);

    await page.goto('/onboarding?step=guess');

    await see(page, 'What did you spend last month?');
    await page
        .locator('[aria-label="Change currency, currently Euro"]')
        .click();
    await see(page, 'Your currency');
    await page.locator('[cmdk-input]').fill('rupee');
    await page.getByText('Indian Rupee', { exact: true }).first().click();
    await expect(
        page.locator('[aria-label="Change currency, currently Indian Rupee"]'),
    ).toBeAttached();
    // The rupee range, started over at its own default.
    await see(page, '60,000');
    await see(page, '250,000+');
    await page.getByText('Lock in my guess', { exact: true }).first().click();
    await see(page, '₹60,000');

    expect((await refresh(user)).currency_code).toBe('INR');
    expect(user.onboarding_answers).toMatchObject({ spending_guess: 6000000 });
});

// =============================================================================
// The wait on a bank, and picking the flow back up
// =============================================================================
/**
 * The sync step is the only screen in the flow that moves on by itself. Every
 * test of it so far has caught it mid-wait; this one lets the bank finish.
 */
test('leaves the syncing step on its own once the bank is done', async ({
    page,
}) => {
    const user = await onboardingStepUser();

    const connection = await createBankingConnection({
        user_id: user.id,
        aspsp_name: 'BBVA',
        status: 'active',
        last_synced_at: null,
    });

    const account = await onboardingStepAccount(user, connection);

    const lastMonth = now().startOfMonth().subMonth();

    for (const [index, merchant] of [
        'MERCADONA',
        'MERCADONA',
        'MERCADONA',
        'REPSOL',
        'REPSOL',
        'ZARA',
    ].entries()) {
        await createTransaction({
            user_id: user.id,
            account_id: account.id,
            category_id: null,
            creditor_name: merchant,
            amount: -21400,
            currency_code: 'EUR',
            transaction_date: lastMonth.addDays(index + 1),
        });
    }

    await loginAs(page, user);

    await page.goto('/onboarding?step=syncing');

    // The wait, counting what the bank has handed over so far.
    await see(page, 'Reading your history');
    await see(page, 'BBVA');
    await see(page, 'Transactions read');

    // The queue finishes while the user is sitting on the screen.
    await update(connection, { last_synced_at: now() });

    // The poll picks it up and hands over to the reveal, with the month it just
    // finished reading in it.
    await see(page, 'Last month');
    await see(page, '1,284');
    await see(page, 'MERCADONA');
});

/**
 * Everything the four questions collected is kept on the user's row as it is
 * answered, and the steps have to read it back — otherwise a user who comes
 * back is asked the same things again, or told they want to "undefined".
 */
test('reads the answers back to a user who comes back to them', async ({
    page,
}) => {
    const user = await onboardingStepUser({
        goal: 'understand',
        today: 'spreadsheet',
        spending_guess: 95000,
    });

    await loginAs(page, user);

    await page.goto('/onboarding?step=plan');

    await see(page, "Here's what happens next");
    await see(page, 'understand where it all goes');
    await see(page, '€950');
    // The header's back arrow, which no test has pressed.
    await page.locator('[aria-label="Back"]').click();
    await see(page, 'What did you spend last month?');
    // The slider opens on the guess that was locked in, not on the default.
    await see(page, '950');
    await page.locator('[aria-label="Back"]').click();
    await see(page, 'How do you keep track today?');
    // The action is shut until a row is picked, so an enabled one is the
    // stored answer having been read back into the step.
    await expect(page.getByRole('button', { name: 'Continue' })).toBeEnabled();
});

/**
 * A bank redirect that dies on iOS drops the user back on a bare /onboarding,
 * which used to restart them from the first screen with their accounts already
 * created. The step they left is remembered in the browser, and the URL is not
 * what carries it.
 */
test('resumes on the step the user left when nothing in the URL says so', async ({
    page,
}) => {
    const user = await onboardingStepUser();

    await loginAs(page, user);

    await page.goto('/onboarding?step=goal');

    await see(page, 'What do you want to change?');
    await page
        .getByText('Understand where it all goes', { exact: true })
        .first()
        .click();
    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'How do you keep track today?');

    // Back to the flow with nothing in the URL to go on. The step is not
    // written back into the query string on a resumed load — see the PR — so
    // what is asserted is the screen itself, and that it is not the first one.
    await page.goto('/onboarding');
    await see(page, 'How do you keep track today?');
    await dontSee(page, 'Find out where your money actually went');

    expect((await refresh(user)).onboarding_answers).toMatchObject({
        goal: 'understand',
    });
});
