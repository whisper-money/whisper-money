import {
    auth,
    captured,
    config,
    count,
    createAccount,
    createAccountBalance,
    createUser,
    endSession,
    expect,
    expectPath,
    fake,
    fakeCurrencyApi,
    now,
    refresh,
    see,
    test,
    verificationLink,
} from '../support';

/**
 * The ways a reader gets back into an account they still own: the emailed reset
 * link, the verification link, a session that died while the screen stayed open,
 * and the log out that is meant to end it.
 *
 * The HTTP side of each of these already has coverage under rust/tests.
 * What only a browser proves is that the page in front of the reader carries the
 * flow through — the form posts, the status message appears, and the redirect
 * lands somewhere real.
 */
test.beforeEach(async () => {
    // None of these flows are about billing, and the paywall would otherwise
    // have a say in where a signed-in user lands.
    await config({ 'subscriptions.enabled': false });
});

test('resets a forgotten password from the emailed link', async ({ page }) => {
    await fake('notifications');

    const user = await auth.user({ email: 'forgetful@example.com' });

    await page.goto('/forgot-password');

    await see(page, 'Forgot password');
    await page.locator('[name="email"]').fill('forgetful@example.com');
    await page.getByTestId('email-password-reset-link-button').click();
    await see(page, 'We have emailed your password reset link');

    const { records } = await captured('notifications');
    const { token } = records[0].payload;

    await page.goto(
        `/reset-password/${token}?email=${encodeURIComponent(user.email)}`,
    );

    await see(page, 'Reset password');
    await page.locator('[name="password"]').fill('a-fresh-start-2026');
    await page
        .locator('[name="password_confirmation"]')
        .fill('a-fresh-start-2026');
    await page.getByTestId('reset-password-button').click();
    await see(page, 'Your password has been reset');
    await expectPath(page, '/login');

    // The old password is gone rather than merely unused, which is the whole
    // point of a reset for an account whose old one leaked.
    await page.locator('[name="email"]').fill(user.email);
    await page.locator('[name="password"]').fill(auth.PASSWORD);
    await page.getByTestId('login-button').click();
    await see(page, 'These credentials do not match our records');

    await page.locator('[name="email"]').fill(user.email);
    await page.locator('[name="password"]').fill('a-fresh-start-2026');
    await page.getByTestId('login-button').click();
    await see(page, 'Dashboard');
    await expectPath(page, '/dashboard');
});

test('verifies a new email address from the signed link', async ({ page }) => {
    await fake('notifications');

    // The language is pinned because this user has never made a request: without
    // it the app would take whatever Accept-Language the browser happens to send.
    const user = await createUser(
        { locale: 'en' },
        'notOnboarded',
        'unverified',
        'withoutTwoFactor',
    );

    await page.goto('/login');

    await auth.signIn(page, user);

    await see(page, 'Verify email');
    await expectPath(page, '/email/verify');
    await page
        .getByText('Resend verification email', { exact: true })
        .first()
        .click();
    await see(page, 'A new verification link has been sent');

    const { records } = await captured('notifications');
    expect(records).toHaveLength(1);

    await page.goto(verificationLink(user));

    // A brand new account has nothing to show on the dashboard yet, so a
    // verified one is handed straight to onboarding.
    await see(page, 'Find out where your money actually went');
    await expectPath(page, '/onboarding');

    expect((await refresh(user)).email_verified_at).not.toBeNull();
});

test('reloads to the login page when the session died under an open screen', async ({
    page,
}) => {
    // The accounts screen prices every balance in the reader's own currency, so
    // it asks for a rate even when there is nothing to convert.
    await fakeCurrencyApi();

    const user = await auth.user();

    const account = await createAccount({
        user_id: user.id,
        name: 'Stale Screen Account',
        currency_code: user.currency_code,
        type: 'checking',
    });

    await createAccountBalance({
        account_id: account.id,
        balance_date: now().subMonth().startOfMonth().toDateString(),
        balance: 123456,
    });

    // The screen a reader leaves open: loaded while the session was alive, with
    // a write behind a button they have not pressed yet. Opened in the browser
    // that signed in, not a fresh `visit()`: that browser holds the cookie that
    // sends a returning reader to the login page rather than the sign-up page.
    await auth.signInAndOpenDashboard(page, user);
    await page.goto('/accounts');

    // The balances arrive as a deferred prop, and the dialog reads the last one
    // before it lets anyone type. Both of those reads belong on the near side of
    // the session dying, so the write below is the first request to fail — which
    // is why the amount field, and not just the dialog, is asserted here.
    await see(page, 'Stale Screen Account');
    await see(page, '$1,234.56');
    await page.getByText('Update balance', { exact: true }).first().click();
    await see(page, 'Set the balance for this account on a specific date.');
    await expect(page.locator('#balance-amount')).toBeAttached();

    // The session dies underneath it, which is what SESSION_LIFETIME passing
    // does to a tab nobody closed.
    // The browser keeps its cookies: they just name nobody any more.
    await endSession(page);

    // Saving now answers 401, and the recovery reloads rather than leaving the
    // reader poking a dead dialog. See resources/js/lib/session-expiry-recovery.ts.
    await page.getByText('Save', { exact: true }).first().click();
    await see(page, 'Log in to your account');
    await expectPath(page, '/login');

    expect(await count('account_balances', { account_id: account.id })).toBe(1);
});

test('ends the session from the user menu', async ({ page }) => {
    const user = await auth.user();

    await auth.signInAndOpenDashboard(page, user);

    await expectPath(page, '/dashboard');

    await auth.signOut(page);

    await see(page, 'Whisper Money');
    await expectPath(page, '/');

    // Navigated rather than visited: `visit()` opens a fresh browser context,
    // which would throw away the cookie that tells the app this browser has
    // signed in before — and with it the reason a guest is sent to the login
    // page instead of the sign-up one.
    await page.goto('/dashboard');
    await see(page, 'Log in to your account');
    await expectPath(page, '/login');
});
