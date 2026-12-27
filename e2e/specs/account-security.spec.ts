import {
    auth,
    config,
    createAccount,
    createAccountBalance,
    expect,
    expectPath,
    fakeCurrencyApi,
    fresh,
    loginAs,
    now,
    refresh,
    see,
    test,
} from '../support';

/**
 * The three things a reader can do to their own account from settings: change
 * the password, delete the account, and change the currency their money is
 * written in. The first two ask for the password and have to refuse a wrong one;
 * the third has to reach the screens that are not the settings page.
 */
test.beforeEach(async () => {
    // None of these are about billing, and an active subscription would block
    // the deletion for reasons of its own.
    await config({ 'subscriptions.enabled': false });
});

test('changes the password and signs in with the new one', async ({ page }) => {
    const user = await auth.user();

    await auth.signInAndOpenDashboard(page, user);

    await page.goto('/settings/password');

    // Knowing the current password is what stops a borrowed session from locking
    // the owner out of their own account.
    await see(page, 'Update password');
    await page
        .locator('[name="current_password"]')
        .fill('not-the-current-password');
    await page.locator('[name="password"]').fill('a-longer-secret-2026');
    await page
        .locator('[name="password_confirmation"]')
        .fill('a-longer-secret-2026');
    await page.getByTestId('update-password-button').click();
    await see(page, 'The password is incorrect');

    // Nothing was written.
    expect((await fresh(user)).password).toBe(user.password);

    await page.locator('[name="current_password"]').fill(auth.PASSWORD);
    await page.locator('[name="password"]').fill('a-longer-secret-2026');
    await page
        .locator('[name="password_confirmation"]')
        .fill('a-longer-secret-2026');
    await page.getByTestId('update-password-button').click();
    await see(page, 'Saved');

    await auth.signOut(page);

    await auth.signInAndOpenDashboard(page, user, 'a-longer-secret-2026');
    await expectPath(page, '/dashboard');
});

test('deletes the account once the password confirms it', async ({ page }) => {
    const user = await auth.user();

    await auth.signInAndOpenDashboard(page, user);

    await page.goto('/settings/delete-account');

    await see(page, 'Please proceed with caution, this cannot be undone');
    await page.getByTestId('delete-user-button').click();
    await see(page, 'Are you sure you want to delete your account?');
    await page.locator('[name="password"]').fill('not-the-current-password');
    await page.getByTestId('confirm-delete-user-button').click();
    await see(page, 'The password is incorrect');

    expect((await fresh(user)).deleted_at).toBeNull();

    await page.locator('[name="password"]').fill(auth.PASSWORD);
    await page.getByTestId('confirm-delete-user-button').click();
    await see(page, 'Whisper Money');
    await expectPath(page, '/');

    expect((await fresh(user)).deleted_at).not.toBeNull();
});

test('writes amounts in the currency and region the profile picks', async ({
    page,
}) => {
    // Every rate is 1:1, so the only thing that can move the figure below is the
    // currency and region the profile is set to.
    await fakeCurrencyApi();

    const user = await auth.user();

    const account = await createAccount({
        user_id: user.id,
        name: 'Everyday Account',
        currency_code: 'USD',
        type: 'checking',
    });

    await createAccountBalance({
        account_id: account.id,
        balance_date: now().subMonth().startOfMonth().toDateString(),
        balance: 123456,
    });

    await loginAs(page, user);

    await page.goto('/accounts');

    await see(page, 'Everyday Account');
    await see(page, '$1,234.56');

    await page.goto('/settings/account');

    await see(page, 'Profile information');
    await page.locator('[data-testid="currency-code-select"]').click();
    await page.locator('[role="option"]:has-text("EUR - Euro")').click();
    await page.locator('[data-testid="format-locale-select"]').click();
    await page.locator('[role="option"]:has-text("Spain")').click();
    await page.getByTestId('update-profile-button').click();
    await see(page, 'Saved');

    expect((await refresh(user)).currency_code).toBe('EUR');
    expect(user.format_locale).toBe('es-ES');

    await page.goto('/accounts');

    // Spain writes the symbol last and swaps the separators, so this one string
    // carries both halves of what was just saved.
    await see(page, 'Everyday Account');
    await see(page, '1.234,56 €');
});
