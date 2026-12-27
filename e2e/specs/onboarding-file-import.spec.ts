import {
    ANIMATIONS_SETTLED,
    createAccount,
    createBankingConnection,
    createUser,
    expectScript,
    iPhone14Pro,
    loginAs,
    now,
    ROOT,
    type Row,
    screenshot,
    see,
    test,
    update,
} from '../support';

/**
 * The file import at phone width, now that it is screens of the flow rather
 * than a drawer on top of it.
 *
 * The change is what these look like, so the PR is reviewed on them rather than
 * on the diff. The CSV in `assets/` is six months of movements with the totals
 * line every bank export leaves at the bottom, which is what the results screen
 * is written about.
 */
const movements = `${ROOT}/e2e/assets/onboarding-import-movements.csv`;

async function importUser(): Promise<Row> {
    return await createUser(
        {
            email_verified_at: now(),
            currency_code: 'EUR',
            format_locale: 'en-US',
        },
        'notOnboarded',
    );
}

/** One account a file can go into, which is the case that asks nothing. */
async function userWithOneAccount(): Promise<Row> {
    const user = await importUser();

    await createAccount({
        user_id: user.id,
        name: 'Everyday account',
        type: 'checking',
        currency_code: 'EUR',
    });

    return user;
}

test('captures the question the drawer never asked', async ({ page }) => {
    const user = await userWithOneAccount();

    await createAccount({
        user_id: user.id,
        name: 'Rainy day',
        type: 'savings',
        currency_code: 'EUR',
    });

    // A connected account is on the list to be ruled out, not to be picked.
    const connection = await createBankingConnection({ user_id: user.id });
    await createAccount({
        user_id: user.id,
        name: 'Cuenta Nómina',
        type: 'checking',
        currency_code: 'EUR',
        banking_connection_id: connection.id,
    });

    await loginAs(page, user);

    // Loaded as a desktop, where the file step comes first, and then narrowed.
    await page.goto('/onboarding?step=import-transactions');
    await page.setViewportSize({ width: 430, height: 932 });
    await see(page, 'Which account is this file from?');
    await see(page, 'Everyday account');
    await see(page, 'syncing from the bank');
    await see(page, 'you end up with everything twice');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'import-pick-account');
});

test('captures the file screen, and what it promises about the file', async ({
    page,
}) => {
    await loginAs(page, await userWithOneAccount());

    // Loaded as a desktop, where the file step comes first, and then narrowed.
    await page.goto('/onboarding?step=import-transactions');
    await see(page, 'Bring in your history');
    await page.setViewportSize({ width: 430, height: 932 });
    await see(page, 'Drop the file here');
    await see(page, 'in your browser');
    // The ways past the step for someone with no file to hand.
    await see(page, 'No file? Type last month in round figures');
    await see(page, 'Skip for now');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'import-upload');
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('opens on the round figures on a phone, with the file one row away', async ({
        page,
    }) => {
        const user = await userWithOneAccount();
        await update(user, { onboarding_answers: { spending_guess: 200000 } });

        await loginAs(page, user);

        await page.goto('/onboarding?step=import-transactions');
        await see(page, 'Last month, in round figures');
        await see(page, 'of the €2,000 you guessed');
        await see(page, 'Have the bank file?');
        await see(page, 'Rather do it on a computer?');
        await expectScript(page, ANIMATIONS_SETTLED);
        await screenshot(page, 'import-quick-expenses');
        await page
            .getByText('Have the bank file?', { exact: true })
            .first()
            .click();
        await see(page, 'Bring in your history');
    });
});

test('captures the columns we guessed, for the user to disagree with', async ({
    page,
}) => {
    await loginAs(page, await userWithOneAccount());

    // Loaded as a desktop, where the file step comes first, and then narrowed.
    await page.goto('/onboarding?step=import-transactions');
    await see(page, 'Bring in your history');
    await page.setViewportSize({ width: 430, height: 932 });
    await page.locator('input[type="file"]').setInputFiles(movements);
    await see(page, 'Did we read it right?');
    await see(page, 'Fecha valor');
    await see(page, 'Concepto');
    await see(page, 'Importe');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'import-columns');
});

test('captures the movements before a single one is saved', async ({
    page,
}) => {
    await loginAs(page, await userWithOneAccount());

    // Loaded as a desktop, where the file step comes first, and then narrowed.
    await page.goto('/onboarding?step=import-transactions');
    await see(page, 'Bring in your history');
    await page.setViewportSize({ width: 430, height: 932 });
    await page.locator('input[type="file"]').setInputFiles(movements);
    await see(page, 'Did we read it right?');
    await page.getByText("That's right", { exact: true }).first().click();
    await see(page, '312 transactions');
    await see(page, 'Nothing is saved until you say the word');
    await see(page, 'Import 312 transactions');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'import-preview');
});

test('captures the progress, and the results the file left behind', async ({
    page,
}) => {
    await loginAs(page, await userWithOneAccount());

    // Loaded as a desktop, where the file step comes first, and then narrowed.
    await page.goto('/onboarding?step=import-transactions');
    await see(page, 'Bring in your history');
    await page.setViewportSize({ width: 430, height: 932 });
    await page.locator('input[type="file"]').setInputFiles(movements);
    await see(page, 'Did we read it right?');
    await page.getByText("That's right", { exact: true }).first().click();
    await see(page, 'Import 312 transactions');

    // Progress is reported a batch of 20 at a time. The fourth one waits until
    // the screen has been seen at the end of the third.
    let sent = 0;
    let release = () => {};
    const seen = new Promise<void>((done) => (release = done));
    await page.route('**/transactions', async (route) => {
        if (route.request().method() === 'POST' && ++sent > 60) {
            await seen;
        }

        await route.continue();
    });
    await page
        .getByText('Import 312 transactions', { exact: true })
        .first()
        .click();
    await see(page, 'Bringing them in');
    await see(page, '60 of 312');
    await screenshot(page, 'import-progress');
    release();

    // The two rows at the bottom of the file have no date, so they never
    // reached the import — and the user would otherwise never hear about them.
    await see(page, "we couldn't read");
    await see(page, 'What went wrong');
    await see(page, '2 rows');
    await see(page, 'Continue with 312');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'import-partial');
});

test('captures the PDF every bank offers first', async ({ page }) => {
    await loginAs(page, await userWithOneAccount());

    // Loaded as a desktop, where the file step comes first, and then narrowed.
    await page.goto('/onboarding?step=import-transactions');
    await see(page, 'Bring in your history');
    await page.setViewportSize({ width: 430, height: 932 });
    await page
        .locator('input[type="file"]')
        .setInputFiles(`${ROOT}/e2e/assets/onboarding-import-statement.pdf`);
    await see(page, "We can't read that one");
    await see(page, 'PDF is not supported');
    await see(page, 'Connect the bank instead');
    await expectScript(page, ANIMATIONS_SETTLED);
    await screenshot(page, 'import-upload-error');
});
