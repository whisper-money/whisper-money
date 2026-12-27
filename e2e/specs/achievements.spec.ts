import {
    config,
    containing,
    createAccount,
    createAchievement,
    createMonthlySummary,
    createTransaction,
    createUser,
    day,
    dontSee,
    expect,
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
 * The progress screen, in a browser.
 *
 * What the screen is handed is already pinned by rust/tests, so
 * what is asserted here is only what a browser can prove: that an earned medal
 * is drawn with its name and a locked one is not, that the share dialog builds
 * the URL the reader asked for, and that the two things the shell says out loud
 * — the categorize nudge and the medal announcement — appear and stay away.
 *
 * Chromium is never started for a card: a stand-in leaves a 1x1 PNG for each, so
 * the pictures paint like the real thing.
 */
test.beforeEach(async () => {
    // Not what this screen is about, and the gate itself is covered elsewhere.
    await config({ 'subscriptions.enabled': false });

    // A frozen clock: the nudge counts the month in progress, so a run started
    // on the last second of a month must not read a different month by the time
    // the page renders.
    await travelTo(day('2026-03-10 09:00:00'));

    await fakeCardBrowser();
});

test.afterEach(async () => {
    await forgetStoredCards();
});

/**
 * A reader the visit tracker will leave alone.
 *
 * `last_active_at` is now, so the middleware that carries a run forward sees the
 * same day inside its throttle and writes nothing: the streak the test set up is
 * the streak the page draws.
 */
async function medalReader(streak: number = 5): Promise<Row> {
    const user = await createUser(
        { currency_code: 'EUR', locale: 'en' },
        'onboarded',
    );

    await update(user, {
        last_active_at: now(),
        visit_streak: streak,
        longest_visit_streak: streak,
    });

    return user;
}

async function medalFor(
    user: Row,
    key: string,
    attributes: Row = {},
): Promise<Row> {
    return await createAchievement({
        key: key,
        user_id: user.id,
        space_id: user.current_space_id,
        ...attributes,
    });
}

test('names what was earned and the next rung, and keeps the rest to itself', async ({
    page,
}) => {
    // Three days of visits against a five-month saving streak: two different
    // runs, counted from two different places, so a screen that read one off
    // the other would print the wrong number somewhere below.
    const user = await medalReader(/* streak */ 3);
    await medalFor(user, 'hygiene.1');
    await medalFor(user, 'net_worth.1');
    // The saving streak in the overview is read off the last report, so the two
    // screens cannot disagree about the same number.
    await createMonthlySummary(
        { user_id: user.id, space_id: user.current_space_id },
        'sent',
    );

    await loginAs(page, user);

    await page.goto('/progress');

    await see(page, 'Progress');
    await see(
        page,
        'Every milestone your money has crossed, dated when it actually happened.',
    );
    // The overview: what is on the shelf, the live saving streak, the last one in.
    await see(page, 'Unlocked');
    await see(page, 'of 59');
    await see(page, 'Saving streak');
    await see(page, '5 months');
    // Earned, so it is named and carries its milestone.
    await see(page, 'First closed month');
    await see(page, 'Net worth');
    // The next rung of a track arrives named: thirteen identical
    // silhouettes say nothing about what there is to chase.
    await see(page, 'First bank connected');
    // Everything past it does not. This one is two rungs along the same
    // track, and its name must not be anywhere on the page.
    await dontSee(page, '3 connected accounts');
    // The road ahead, folded into one slot per track.
    await see(page, 'to come');
    // Every one of the thirteen ladders is drawn.
    await see(page, 'Visit streaks');
    await see(page, 'Data hygiene');
    await see(page, 'Momentum');
    // The pill in the header counts the visit run as it stands today, which
    // is not the saving streak the overview reads off the last report.
    await expect(
        page.locator('button[aria-label="Visit streak: 3 days"]'),
    ).toBeAttached();
});

test('shares a medal, with and without the amount on it', async ({ page }) => {
    // One medal, so the share button on its cell is the only one on the screen.
    // A money one, because leaving the figure off is the choice this dialog adds.
    const user = await medalReader();
    await medalFor(user, 'net_worth.1');

    await loginAs(page, user);

    await page.goto('/progress');

    await see(page, 'Net worth');
    await page.locator('[aria-label="Share this medal"]').click();
    await see(page, 'Share this medal');
    await see(
        page,
        'Pick a shape and a skin. Nothing leaves your device until you send it.',
    );
    await see(page, 'Post · 4:5');
    await see(page, 'Story · 9:16');
    // The picture the reader is about to post, drawn from the same URL the
    // share sheet will hand over.
    await expect(page.locator('[role="dialog"] img')).toBeAttached();
    // Saving it is the fallback for a browser whose share sheet cannot
    // carry files, so it is always offered.
    await expect(page.locator('[role="dialog"] a[download]')).toBeAttached();
    await expect(page.locator('[role="dialog"] a[download]')).toHaveAttribute(
        'href',
        containing('amount=1'),
    );
    await expect(page.locator('[role="dialog"] a[download]')).toHaveAttribute(
        'download',
        containing('whisper-money-net_worth-1-feed-light.png'),
    );
    // Off, the medal still says what it is; the figure stops being a
    // statement about how much money somebody has.
    await see(page, 'Leave the amount off');
    await page
        .getByText('Leave the amount off', { exact: true })
        .first()
        .click();
    await expect(page.locator('[role="dialog"] a[download]')).toHaveAttribute(
        'href',
        containing('amount=0'),
    );
});

test('asks for the uncategorized month, and stops asking once it is snoozed', async ({
    page,
}) => {
    const user = await medalReader();
    // Past the dashboard's 14 "Finish setting up" days, which keep this
    // prompt quiet while the card asks for the same work.
    await update(user, { onboarded_at: now().subDays(15) });

    // The month in progress, which is the pile the nudge is about: the sweep
    // reads closed months, this asks about the one nobody has tidied yet.
    const account = await createAccount({
        user_id: user.id,
        currency_code: 'EUR',
    });
    await createTransaction.many(2, () => ({
        user_id: user.id,
        space_id: user.current_space_id,
        account_id: account.id,
        category_id: null,
        transaction_date: now(),
        currency_code: 'EUR',
    }));

    await loginAs(page, user);

    await page.goto('/progress');

    await see(page, '2 uncategorized transactions');
    await see(
        page,
        'A month with everything categorized is a month you can actually read.',
    );
    await see(page, 'Categorize');
    await page.getByText('Not now', { exact: true }).first().click();
    await dontSee(page, '2 uncategorized transactions');

    // Kept on the reader rather than in this browser, so saying "not now" on
    // the laptop says it on the phone too.
    await page.reload();
    await see(page, 'Progress');
    await dontSee(page, '2 uncategorized transactions');

    expect(
        (await fresh(user)).uncategorized_prompt_snoozed_until > String(now()),
    ).toBe(true);
});

test('announces a medal this browser has not been told about', async ({
    page,
}) => {
    // Written apart in time on purpose: which medal the shell announces is the
    // last visit one the reader was given, and two rows sharing a timestamp
    // would leave that order to their random ids.
    const user = await medalReader();
    await medalFor(user, 'visits.1', { created_at: now().subMinutes(2) });
    await medalFor(user, 'visits.2', { created_at: now().subMinutes(1) });

    await loginAs(page, user);

    await page.goto('/progress');

    // Nothing is announced on a browser that has never been told anything: the
    // shelf may be years old, and greeting it with an old medal would be a lie.
    // This first load only takes note of where the reader stands.
    await see(page, 'Progress');
    await dontSee(page, 'Medal unlocked');

    // A third day's medal lands, the way the request that earns it would leave
    // it: on the shelf, with the browser still remembering the second.
    await medalFor(user, 'visits.3', { created_at: now() });

    await page.reload();
    await see(page, 'Medal unlocked');
    await see(page, 'Visit streak');
    await see(page, 'See it');
});
