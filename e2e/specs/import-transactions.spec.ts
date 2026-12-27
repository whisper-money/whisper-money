import {
    createCategory,
    createUser,
    dontSee,
    loginAs,
    see,
    test,
} from '../support';

test('offers to import without an account when none exist', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');
    await createCategory({ user_id: user.id });

    await loginAs(page, user);

    await page.goto('/transactions');

    await see(page, 'Transactions');
    await page.locator('button[aria-label="Import transactions"]').click();
    await see(page, "Upload the file and we'll create it");
    await dontSee(page, 'No accounts found');
});
