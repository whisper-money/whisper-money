import {
    attachLabel,
    config,
    createCategory,
    createLabel,
    dontSee,
    expect,
    loginAs,
    planning,
    refresh,
    row,
    see,
    test,
} from '../support';

/**
 * Labels end to end: created and edited on /settings/labels, and carried by a
 * transaction on /transactions until the label is deleted.
 *
 * rust/tests covers the endpoints. The half only a browser
 * shows is the badge on the transactions list, which is rendered from the page
 * props rather than from the transaction row itself — deleting the label has to
 * take the badge with it.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });
});

test('creates a label and then renames it with a different colour', async ({
    page,
}) => {
    const user = await planning.user();

    await loginAs(page, user);

    await page.goto('/settings/labels');

    await see(page, 'Categories, labels & rules');
    await page.locator('button:has-text("Create Label")').click();
    await see(page, 'Add a new label to tag your transactions.');
    await page.locator('#name').fill('Holiday');
    await page
        .locator('[role="dialog"] button:has-text("Select a color")')
        .click();
    await page.locator('[role="option"]:has-text("blue")').click();
    await page.locator('[role="dialog"] button[type="submit"]').click();
    await see(page, 'Holiday');
    await see(page, 'BLUE');

    const label = await row('labels', { user_id: user.id });

    expect(label.name).toBe('Holiday');
    expect(label.color).toBe('blue');

    await page.locator('button:has-text("Open menu")').click();
    await page.locator('[role="menuitem"]:has-text("Edit")').click();
    await see(page, 'Update the label information.');
    await page.locator('#name').fill('Holiday 2026');
    // The trigger already carries the current colour, so there is no
    // placeholder to click here.
    await page.locator('[role="dialog"] button[role="combobox"]').click();
    await page.locator('[role="option"]:has-text("teal")').click();
    await page.locator('[role="dialog"] button[type="submit"]').click();
    await see(page, 'Holiday 2026');
    await see(page, 'TEAL');

    await refresh(label);

    expect(label.name).toBe('Holiday 2026');
    expect(label.color).toBe('teal');
});

test('shows a label on the transactions list and drops it when the label is deleted', async ({
    page,
}) => {
    const user = await planning.user();
    const account = await planning.account(user, 'Everyday Checking');
    const category = await createCategory({ user_id: user.id, name: 'Travel' });
    const label = await createLabel({
        user_id: user.id,
        name: 'Tokyo trip',
        color: 'blue',
    });

    await attachLabel(
        await planning.transaction(
            user,
            account,
            'Flight to Tokyo',
            -42010,
            category.id,
        ),
        label,
    );

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Flight to Tokyo');
    await see(page, 'Tokyo trip');

    await page.goto('/settings/labels');
    await see(page, 'Tokyo trip');
    await page.locator('button:has-text("Open menu")').click();
    await page.locator('[role="menuitem"]:has-text("Delete")').click();
    await see(page, 'Delete Label');
    await page.locator('[role="dialog"] button[type="submit"]').click();
    await see(page, 'No labels found.');

    expect((await row('labels', { id: label.id })).deleted_at).not.toBeNull();

    await page.goto('/transactions');
    // The transaction keeps its history, the badge goes with the label.
    await see(page, 'Flight to Tokyo');
    await dontSee(page, 'Tokyo trip');
});
