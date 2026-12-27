import {
    config,
    dontSee,
    expect,
    fresh,
    loginAs,
    type Page,
    planning,
    type Row,
    see,
    test,
} from '../support';

/**
 * Taking an account off the board, in the two ways the app offers: archiving
 * it, which stops it counting anywhere, and hiding it, which only takes its
 * card off the dashboard.
 *
 * The endpoints have tests of their own in rust/tests. What a browser
 * adds is that the account really does leave the surfaces the archive dialog
 * promises it will — the accounts list and the dashboard, which is what #880
 * was about — and that the archived section at the bottom of the accounts page
 * is still a way back.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });
});

/**
 * Waits until the history is back on the entry it held before a dialog opened.
 *
 * An open dialog owns a history entry (see useBackCloses), and closing it from
 * its own form pops that entry with a `history.go(-1)` fired after the page
 * already shows the result. A navigation started while that pop is on its way
 * gets aborted by it (net::ERR_ABORTED), so this has to come first.
 */
async function waitForDialogEntryToBePopped(
    page: Page,
    entryIndex: number,
): Promise<void> {
    const popped = await page.evaluate<Row>(`new Promise((resolve) => {
    const deadline = performance.now() + 5000;
    const check = () => {
        if (navigation.currentEntry.index === ${entryIndex}) {
            resolve(true);
        } else if (performance.now() > deadline) {
            resolve(false);
        } else {
            setTimeout(check, 10);
        }
    };
    check();
})`);

    expect(popped).toBe(true);
}

test('archives an account off the accounts page and the dashboard, and brings it back', async ({
    page,
}) => {
    const user = await planning.user();
    const kept = await planning.account(user, 'Everyday Checking');
    const archived = await planning.account(user, 'Old Savings', 'savings');

    await planning.balance(kept, 250000);
    await planning.balance(archived, 500000);

    await loginAs(page, user);

    await page.goto(`/accounts/${archived.id}`);
    await see(page, 'Old Savings');
    const entryBeforeDialog = Number(
        await page.evaluate('navigation.currentEntry.index'),
    );

    await page.locator('[aria-label="More options"]').click();
    await page.locator('[role="menuitem"]:has-text("Archive account")').click();
    await see(page, 'Archive account');
    await see(
        page,
        'It disappears from the dashboard and from the accounts page.',
    );
    await page.locator('[role="dialog"] button[type="submit"]').click();
    // Not assertSee('Archived'): it matches case-insensitively, and the
    // dialog's own "the archived accounts at the bottom" passes it before
    // the request is even sent. The badge only renders from the props the
    // PATCH sends back, so seeing it means the archive is saved.
    await expect(
        page.locator('[data-slot="badge"]:text-is("Archived")'),
    ).toBeVisible();

    expect((await fresh(archived)).archived_at).not.toBeNull();

    await waitForDialogEntryToBePopped(page, entryBeforeDialog);

    await page.goto('/dashboard');
    await see(page, 'Everyday Checking');
    await dontSee(page, 'Old Savings');

    // On the accounts page it leaves the list for the archived section at the
    // bottom, collapsed until opened, which is where it is brought back from.
    await page.goto('/accounts');
    await see(page, 'Everyday Checking');
    await see(page, 'Archived accounts (1)');
    await dontSee(page, 'Old Savings');
    await page.locator('button:has-text("Archived accounts (1)")').click();
    await see(page, 'Old Savings');
    await page.locator('button:has-text("Unarchive")').click();
    await dontSee(page, 'Archived accounts (1)');
    await see(page, 'Old Savings');

    expect((await fresh(archived)).archived_at).toBeNull();
});

test('hides an account from the dashboard without taking it off the accounts page', async ({
    page,
}) => {
    const user = await planning.user();
    const kept = await planning.account(user, 'Everyday Checking');
    const hidden = await planning.account(user, 'Holiday Fund', 'savings');

    await planning.balance(kept, 250000);
    await planning.balance(hidden, 120000);

    await loginAs(page, user);

    await page.goto('/dashboard');

    await see(page, 'Holiday Fund');
    await page.locator('[aria-label="Edit accounts"]').click();
    await see(page, 'Toggle visibility and drag to reorder.');

    // The eye flips locally and nothing else on screen moves when the request
    // comes back, so the test listens for the PATCH's own Inertia finish event.
    // Waiting for the network to go quiet is not enough: it can settle before
    // the PATCH has even gone out. The listener goes in first, and the IIFE
    // keeps script() from awaiting the promise before the click.
    await page.evaluate(`(() => {
    window.visibilitySaved = new Promise((resolve) => {
        document.addEventListener('inertia:finish', function onFinish({ detail: { visit } }) {
            if (visit.method !== 'patch') {
                return;
            }
            document.removeEventListener('inertia:finish', onFinish);
            resolve(true);
        });
        setTimeout(() => resolve(false), 15000);
    });
})()`);

    // Accounts are listed by name, so "Holiday Fund" is the second row.
    await page.locator('[aria-label="Hide from dashboard"] >> nth=1').click();

    expect(await page.evaluate('window.visibilitySaved')).toBe(true);
    expect((await fresh(hidden)).hidden_on_dashboard).toBe(1);

    await page.goto('/dashboard');
    await see(page, 'Everyday Checking');
    await dontSee(page, 'Holiday Fund');

    // Hiding is only about the dashboard: the account is still there.
    await page.goto('/accounts');
    await see(page, 'Holiday Fund');
});
