import {
    ANIMATIONS_SETTLED,
    createAccount,
    createAccountBalance,
    createBankingConnection,
    createTransaction,
    createUser,
    dontSee,
    expectScript,
    loginAs,
    Moment,
    now,
    type Row,
    screenshot,
    see,
    test,
} from '../support';

/**
 * Step 7 at phone width: the month the user guessed at, answered.
 *
 * This is the screen the whole flow is built towards, so the PR is reviewed on
 * what it looks like rather than on the diff. The figures below are a month
 * that adds up to €1,847 against a €1,200 guess, and nine subscriptions that
 * have charged the same amount three months running.
 */
async function userWhoGuessed(guess: number): Promise<Row> {
    return await createUser(
        {
            email_verified_at: now(),
            currency_code: 'EUR',
            format_locale: 'en-US',
            onboarding_answers: { spending_guess: guess },
        },
        'notOnboarded',
    );
}

/** What the user paid, by merchant, in minor units. */
async function spend(
    account: Row,
    month: Moment,
    byMerchant: Record<string, number[]>,
): Promise<void> {
    let day = 0;

    for (const [merchant, amounts] of Object.entries(byMerchant)) {
        for (const amount of amounts) {
            await createTransaction({
                user_id: account.user_id,
                account_id: account.id,
                category_id: null,
                transaction_date: month.addDays(++day % 27),
                amount: -amount,
                currency_code: 'EUR',
                creditor_name: merchant,
            });
        }
    }
}

/** The nine charges that have not moved in three months. */
const SUBSCRIPTIONS = {
    NETFLIX: [1299],
    SPOTIFY: [1099],
    'BASIC-FIT': [3990],
    VODAFONE: [4500],
    IBERDROLA: [7820],
    'MUTUA SEGUROS': [6240],
    ICLOUD: [299],
    'CANAL DE ISABEL II': [2130],
    FILMIN: [799],
};

/** Everything else the month was made of, none of it big enough to be named. */
const ODDS_AND_ENDS = {
    REPSOL: [7150, 4800],
    ZARA: [8995],
    'EL CORTE INGLES': [11560],
    'FARMACIA GOYA': [2340],
    'BAR MANOLO': [1850, 2200, 3100],
    UBER: [1420, 980],
    DECATHLON: [6230],
    CARREFOUR: [11800],
    TELETAXI: [1200],
    CINESA: [1980],
    'PANADERIA LA ESPIGA': [840, 620],
    'CASA DEL LIBRO': [3490],
    IKEA: [9650],
    STARBUCKS: [540, 480],
    CORREOS: [300],
    SHELL: [8450],
    'MEDIA MARKT': [8449],
};

test('captures the answer to the guess the flow opened with', async ({
    page,
}) => {
    const user = await userWhoGuessed(120000);
    const account = await createAccount({
        user_id: user.id,
        name: 'Cuenta Nómina',
        type: 'checking',
        currency_code: 'EUR',
    });

    const lastMonth = now().startOfMonth().subMonth();

    await spend(account, lastMonth, {
        MERCADONA: [8940, 7620, 10210, 4430],
        GLOVO: [5200, 4750, 4850],
        AMAZON: [6400, 3100, 2600],
        ...ODDS_AND_ENDS,
    });

    // The same nine charges, unchanged, in each of the last three months.
    for (const back of [0, 1, 2]) {
        await spend(account, lastMonth.subMonths(back), SUBSCRIPTIONS);
    }

    // The long tail the next step has to sort: one movement each, months back,
    // so they count as merchants without touching the month being revealed.
    await createTransaction.many(118, (index) => ({
        user_id: user.id,
        account_id: account.id,
        category_id: null,
        transaction_date: lastMonth.subMonths(5),
        currency_code: 'EUR',
        creditor_name: `COMERCIO ${String(index + 1).padStart(3, '0')}`,
        amount: -1000 - index,
    }));

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=reveal');
    await see(page, 'Last month');
    await see(page, '1,847');
    await see(page, 'You guessed');
    await see(page, 'MERCADONA');
    await see(page, 'Who you paid most');
    await see(page, 'Sort my merchants');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'reveal-spending');
});

test('captures what someone with no movements gets instead', async ({
    page,
}) => {
    const user = await userWhoGuessed(120000);

    const pension = await createAccount({
        user_id: user.id,
        name: 'Plan de pensiones',
        type: 'retirement',
        currency_code: 'EUR',
    });
    const connection = await createBankingConnection({ user_id: user.id });
    const broker = await createAccount({
        user_id: user.id,
        name: 'Indexa Capital',
        type: 'investment',
        currency_code: 'EUR',
        banking_connection_id: connection.id,
    });
    const mortgage = await createAccount({
        user_id: user.id,
        name: 'Hipoteca',
        type: 'loan',
        currency_code: 'EUR',
    });

    for (const [account, balance] of [
        [pension, 1840000],
        [broker, 1489000],
        [mortgage, 205000],
    ] as const) {
        await createAccountBalance({
            account_id: account.id,
            balance_date: now().subDay(),
            balance: balance,
        });
    }

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=reveal');
    await see(page, 'You’re worth');
    await see(page, '€31,240');
    await see(page, 'Plan de pensiones');
    await see(page, 'Added by hand');
    await see(page, 'Connected');
    await see(page, 'Add a current account');
    await see(page, 'Continue without one');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'reveal-assets');
});

/**
 * The month still running, for the user whose only history is this one — a file
 * exported this week, or a bank connected on the 2nd.
 *
 * It is the one reveal with no verdict on it: six days of a month set against a
 * guess about a whole one produced "You came in €1,119 under — almost nobody
 * misses this way", which is a compliment nobody earned.
 */
test('captures the month that has not finished, without a verdict on it', async ({
    page,
}) => {
    const user = await userWhoGuessed(120000);
    const account = await createAccount({
        user_id: user.id,
        name: 'Cuenta Nómina',
        type: 'checking',
        currency_code: 'EUR',
    });

    await spend(account, now().startOfMonth(), {
        MERCADONA: [4210, 3180],
        GLOVO: [2650],
        'BAR MANOLO': [1850, 2200],
        UBER: [1420],
    });

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=reveal');
    await see(page, 'This month so far');
    await see(page, '155');
    await see(page, 'The month isn’t over');
    await dontSee(page, 'You guessed');
    await see(page, 'Who you paid most');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'reveal-partial-month');
});
