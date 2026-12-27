import {
    config,
    containing,
    createAchievement,
    createMonthlySummary,
    createUser,
    day,
    dontSee,
    expect,
    expectPath,
    fakeCardBrowser,
    forgetStoredCards,
    fresh,
    loginAs,
    now,
    type Row,
    see,
    test,
    travelTo,
    update,
} from '../support';

/*
 * The monthly report, in a browser.
 *
 * The HTTP side of these screens is already pinned by
 * rust/tests, so what is asserted here is only what a browser
 * can prove: that the frozen figures reach the page as sentences a reader can
 * read, that the public link works for somebody who is not logged in, and that
 * the notice on the dashboard stays put away after a reload.
 *
 * Chromium is never started for a card: a stand-in leaves a 1x1 PNG for each, so
 * the previews paint like the real thing.
 */
test.beforeEach(async () => {
    // Not what these screens are about, and the gate itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    // A frozen clock, so every month label below is the same one on every run
    // and on any day of the month. February 2026 is the month that closed.
    await travelTo(day('2026-03-10 09:00:00'));

    await fakeCardBrowser();
});

test.afterEach(async () => {
    await forgetStoredCards();
});

/**
 * A reader whose February closed, with the figures the factory freezes.
 */
async function summaryReader(): Promise<Row> {
    return await createUser(
        { currency_code: 'EUR', locale: 'en' },
        'onboarded',
    );
}

async function sentSummaryFor(
    user: Row,
    period: string | null = null,
): Promise<Row> {
    return await createMonthlySummary(
        {
            user_id: user.id,
            space_id: user.current_space_id,
            ...(period === null ? {} : { period }),
        },
        'sent',
    );
}

test('lists the months that were sent, newest first, and nothing that was not', async ({
    page,
}) => {
    const user = await summaryReader();
    await sentSummaryFor(user);
    // A month some accounts had not reported when it was worked out. It is
    // still listed, and says so, rather than passing itself off as whole.
    await update(await sentSummaryFor(user, '2026-01'), { complete: false });
    // Drafted but never sent: a month the reader was never told about has no
    // row here, however complete its figures are.
    await createMonthlySummary({
        user_id: user.id,
        space_id: user.current_space_id,
        period: '2025-12',
    });

    await loginAs(page, user);

    await page.goto('/summaries');

    await see(page, 'Monthly summaries');
    await see(page, 'February 2026');
    await see(page, 'January 2026');
    await dontSee(page, 'December 2025');
    // Newest first: the order is the whole of what the list says.
    await expect(
        page
            .locator('[data-testid="summary-row"]:nth-child(1)')
            .getByText('February 2026'),
    ).toBeVisible();
    await expect(
        page
            .locator('[data-testid="summary-row"]:nth-child(2)')
            .getByText('partial month'),
    ).toBeVisible();
});

test('reads one month back as the sentences it was sent with', async ({
    page,
}) => {
    const user = await summaryReader();
    const summary = await sentSummaryFor(user);

    // A medal dated to the month that closed, so the report's own achievements
    // section has something to say.
    await createAchievement({
        key: 'net_worth.1',
        user_id: user.id,
        space_id: user.current_space_id,
        achieved_on: '2026-02-01',
    });

    await loginAs(page, user);

    await page.goto(`/summaries/${summary.id}`);

    await see(page, 'February 2026');
    // Headline and lede, off the frozen cashflow.
    await see(page, 'You saved 35.5% of what you earned in February.');
    await see(page, '5 months in a row in the black, and the best of them.');
    // One row per figure, each comparing against the month before.
    await see(
        page,
        'Your net worth is €160,223.05, €3,165.00 more than when January closed.',
    );
    await see(page, 'That saving is €1,368.05 of the €3,850.00 that came in.');
    await see(
        page,
        'Three categories took €1,733.55 of the €2,481.95 you spent: Housing, Groceries and Restaurants.',
    );
    await see(
        page,
        'Your investment accounts hold €8,240.00 in gains over what you put in.',
    );
    await see(
        page,
        'You met 4 of 6 budgets. You went over on Groceries (+€82.40) and Leisure (+€31.10).',
    );
    await see(
        page,
        'Trip to Japan is at 62.0%: €3,100.00 of the €5,000.00 you set.',
    );
    // The actionable half.
    await see(page, 'Worth five minutes');
    await see(
        page,
        '12 transactions in February have no category, €214.80 in total.',
    );
    await see(page, 'Your access to BBVA expires in 6 days.');
    // The medals the month earned, and the way through to the rest of them.
    await see(page, 'What you unlocked in February');
    await see(page, 'Net worth, €10,000.00.');
    await see(page, 'See all your medals');
    // Every card the month can produce, the chosen one among them.
    await see(page, 'Share your month');
    await see(page, 'Savings rate');
    await see(page, 'Where it went');
    await expect(page.locator('img[alt="Savings rate"]')).toHaveCount(1);
});

test('prints the analysis when there is one, and no empty block when there is not', async ({
    page,
}) => {
    const user = await summaryReader();
    const summary = await sentSummaryFor(user);
    await update(summary, {
        ai_analysis: `Restaurants fell because you ate in.

Housing is the one to watch next month.`,
        ai_generated_at: now(),
    });

    await loginAs(page, user);

    await page.goto(`/summaries/${summary.id}`);

    await see(page, 'Why this happened');
    await see(page, 'Restaurants fell because you ate in.');
    // Blank lines are paragraphs, not one run-on line.
    await see(page, 'Housing is the one to watch next month.');

    // The month whose analysis was never written keeps its figures and drops the
    // block entirely, rather than heading an empty one.
    const without = await sentSummaryFor(user, '2026-01');

    await page.goto(`/summaries/${without.id}`);

    await see(page, 'January 2026');
    await see(page, 'The figures');
    await dontSee(page, 'Why this happened');
});

test('mints a public link, serves it to a stranger, and stops once it is revoked', async ({
    page,
}) => {
    const user = await summaryReader();
    const summary = await sentSummaryFor(user);

    await loginAs(page, user);

    await page.goto(`/summaries/${summary.id}`);

    // No URL exists until the reader asks for one.
    await see(page, 'Create a public link');
    await page
        .getByText('Create a public link', { exact: true })
        .first()
        .click();
    await see(page, 'Revoke the link');
    await see(page, 'Copy');

    const token = (await fresh(summary)).share_token;
    expect(token).not.toBeNull();

    // Nobody is logged in from here: the whole point of the link is that it
    // works for somebody with no account.
    await page.context().clearCookies();

    await page.goto(`/s/${token}`);

    await see(page, 'Track your own money');
    expect(await page.content()).toContain(`monthly-summaries/${summary.id}/`);
    await dontSee(page, '160,223');

    await loginAs(page, user);

    await page.goto(`/summaries/${summary.id}`);

    await page.getByText('Revoke the link', { exact: true }).first().click();
    await see(page, 'Create a public link');

    expect((await fresh(summary)).share_token).toBeNull();

    await page.context().clearCookies();

    await page.goto(`/s/${token}`);
    await see(page, '404');
    await dontSee(page, 'Track your own money');
});

test("opens the share dialog on one of the month's cards", async ({ page }) => {
    const user = await summaryReader();
    const summary = await sentSummaryFor(user);

    await loginAs(page, user);

    await page.goto(`/summaries/${summary.id}`);

    // Five cards, five identical buttons: the first tile is as good as any, and
    // what is under test is the dialog behind them.
    await see(page, 'Share your month');
    await page.locator(':nth-match(button:has-text("Share"), 1)').click();
    await see(
        page,
        'Pick a shape and a skin. Nothing leaves your device until you send it.',
    );
    await see(page, 'Post · 4:5');
    await see(page, 'Story · 9:16');
    await see(page, 'Light');
    await see(page, 'Dark');
    // Saving the picture is the fallback for a browser whose share sheet
    // cannot carry files, so it can never be the thing that is missing.
    await expect(page.locator('[role="dialog"] a[download]')).toBeAttached();
    await expect(page.locator('[role="dialog"] a[download]')).toHaveAttribute(
        'href',
        containing('/feed/light'),
    );
});

test('puts the dashboard notice away for good', async ({ page }) => {
    const user = await summaryReader();
    const summary = await sentSummaryFor(user);

    await loginAs(page, user);

    await page.goto('/dashboard');

    // The notice rides the dashboard's follow-up request, so it arrives after
    // the first paint rather than in it.
    await see(page, 'Your February summary is ready');
    await see(page, 'You saved 35.5% of what you earned in February.');
    await page.locator('[aria-label="Dismiss"]').click();
    await dontSee(page, 'Your February summary is ready');

    // Stored on the summary rather than in this browser, so it is still away
    // after a reload — and would be on any other device too.
    await page.reload();
    await see(page, 'Dashboard');
    await dontSee(page, 'Your February summary is ready');

    expect((await fresh(summary)).dismissed_at).not.toBeNull();
});

test('walks from the dashboard notice into the month and back to the history', async ({
    page,
}) => {
    const user = await summaryReader();
    await sentSummaryFor(user);

    await loginAs(page, user);

    await page.goto('/dashboard');

    await see(page, 'Your February summary is ready');
    await page.getByText('Open it', { exact: true }).first().click();
    await see(page, 'The figures');
    await expectPath(page, /^\/summaries\//);
    await see(page, 'You saved 35.5% of what you earned in February.');
    // The breadcrumb is the way back out to every other month.
    await page.getByText('Summaries', { exact: true }).first().click();
    await see(page, 'Monthly summaries');
    await expectPath(page, '/summaries');
    await see(page, 'February 2026');
});
