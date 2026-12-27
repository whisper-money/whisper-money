import {
    config,
    createAccount,
    createBank,
    createTransaction,
    createUser,
    dontSee,
    expect,
    loginAs,
    now,
    see,
    test,
} from '../support';

/**
 * The onboarding is a phone-first flow: the action lives in a footer pinned to
 * the bottom of the viewport, which the desktop-width tests never exercise
 * (`md:static` unpins it). These walk it at phone width so a footer that
 * covered or intercepted its own button would fail here.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': true });
});

test('walks the first steps on a phone with the action pinned to the footer', async ({
    page,
}) => {
    await createBank({ name: 'Phone Bank' });

    const user = await createUser({ onboarded_at: null });
    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding');
    await see(page, 'Find out where your money actually went');
    await page.getByText('Start', { exact: true }).first().click();
    // The four rows plus the copy push the content past the viewport: the
    // footer button has to stay clickable without scrolling.
    await see(page, 'What do you want to change?');
    await see(page, 'Save for something specific');
    await page
        .getByText('Understand where it all goes', { exact: true })
        .first()
        .click();
    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'How do you keep track today?');
    await page.getByText('In my head', { exact: true }).first().click();
    await page.getByText('Continue', { exact: true }).first().click();
    // The slider and the note below it are the tallest question of the four.
    await see(page, 'What did you spend last month?');
    await page.getByText('Lock in my guess', { exact: true }).first().click();
    await see(page, "Here's what happens next");
    await page.getByText("Let's go", { exact: true }).first().click();
    await see(page, "Let's build the picture");
    // The row names the price; the plan itself is bought at the gate behind
    // it, not chosen at the end of the flow.
    await see(page, 'Standard plan, from');
    await page.getByText('Add one myself', { exact: true }).first().click();
    await see(page, 'Add it yourself');
});

test('moves past categorizing on a phone when nothing came in', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null });
    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=categorize-transactions');
    // Nothing to file, so the step moves on by itself instead of
    // congratulating the user on sorting nothing.
    await dontSee(page, 'Nothing left to teach us');
    // No month was read, so the target step has nothing to build on. It
    // says so on a screen of its own rather than vanishing between the two
    // around it.
    await see(page, 'Your target can wait');
    await page.getByText('Continue', { exact: true }).first().click();
    // Nothing came in, so the closing screen says it is ready, not full.
    await see(page, 'Your dashboard is ready');
});

test('offers the header back arrow only where going back is safe', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null });
    await loginAs(page, user);

    // 'goal' can be backed out of...
    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=goal');
    await expect(page.locator('[aria-label="Back"]')).toBeAttached();

    // ...but the terminal step must not offer it.
    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=complete');
    await see(page, 'Your dashboard is ready');
    await expect(page.locator('[aria-label="Back"]')).toBeHidden();
});

/**
 * The footer is opaque and pinned to the bottom of the viewport for the whole
 * scroll, so anything under it is readable only at the very end of it.
 *
 * Measured at 390px on the AI gate: the row arguing for the free path sat at
 * 686–706 under a footer starting at 676, with 58px of scroll to its name — it
 * cleared by 16px at maximum scroll and by nothing at all at rest, on the screen
 * that asks for money. The floor below is the room that grazing left out.
 */
test('lets the last line clear the pinned footer at 390px', async ({
    page,
}) => {
    await config({ 'subscriptions.enabled': true });

    const user = await createUser({
        onboarded_at: null,
        format_locale: 'en-US',
    });
    const account = await createAccount({
        user_id: user.id,
        type: 'checking',
        currency_code: 'EUR',
    });

    // The same 903 the gate screenshots use: the count is in the screen's own
    // description, so it is what makes the page as tall as it was measured at.
    await createTransaction.many(903, (index) => ({
        user_id: user.id,
        account_id: account.id,
        category_id: null,
        amount: -2200,
        currency_code: 'EUR',
        transaction_date: now().subDays(20),
        creditor_name: `COMERCIO ${String(index % 40).padStart(3, '0')}`,
    }));

    await loginAs(page, user);

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/onboarding?step=ai-suggestions');
    await see(page, 'Or keep sorting by hand');

    const overlap = Number(
        await page.evaluate(`    (async () => {
        window.scrollTo(0, document.documentElement.scrollHeight);
        await new Promise((resolve) => setTimeout(resolve, 300));

        const label = 'Free and unlimited, for as long as you like';
        const last = Array.from(document.querySelectorAll('*'))
            .filter((el) => el.children.length === 0 && el.textContent.trim() === label)
            .pop();
        const footer = document.querySelector('main .sticky');

        return Math.round(
            last.getBoundingClientRect().bottom - footer.getBoundingClientRect().top,
        );
    })()`),
    );

    expect(overlap).toBeLessThanOrEqual(-24);
});
