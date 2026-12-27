import {
    auth,
    config,
    decryptSerialized,
    dontSee,
    encryptSerialized,
    expect,
    expectPath,
    now,
    oneTimePassword,
    refresh,
    requestsSettled,
    type Row,
    see,
    test,
    update,
} from '../support';

/**
 * Two-factor authentication end to end, driven with real codes: the secret the
 * settings screen hands out is read back from the database and turned into a
 * TOTP as an authenticator app would, so nothing here is faked.
 *
 * The three tests are the three ways an account can be locked out by a break in
 * this area — the setup never completing, the challenge never accepting a code,
 * and the switch never turning back off.
 */
test.beforeEach(async () => {
    // Two-factor is not a paid feature, and the gate would otherwise decide
    // where a signed-in user lands.
    await config({ 'subscriptions.enabled': false });
});

/**
 * A user whose two-factor is already confirmed, with recovery codes we can name
 * in an assertion. The app only ever writes these itself, so the shape matters:
 * a JSON list, encrypted, alongside the secret the challenge verifies against.
 */
async function userWithConfirmedTwoFactorForBrowser() {
    const secret = 'JBSWY3DPEHPK3PXP';

    const user = await auth.user();

    await update(user, {
        two_factor_secret: encryptSerialized(secret),
        two_factor_recovery_codes: encryptSerialized(
            JSON.stringify(['aaaaaaaaaa-bbbbbbbbbb', 'cccccccccc-dddddddddd']),
        ),
        two_factor_confirmed_at: now(),
    });

    return [user, secret] as const;
}

/**
 * The recovery codes as the database holds them.
 */
async function twoFactorRecoveryCodesOf(user: Row) {
    return JSON.parse(
        decryptSerialized((await refresh(user)).two_factor_recovery_codes),
    );
}

test('enables two-factor from settings with a code from the secret it shows', async ({
    page,
}) => {
    const user = await auth.user();

    await auth.signInAndOpenDashboard(page, user);

    // The settings screen sits behind a password confirmation, so turning
    // two-factor on costs a borrowed session more than one click.
    await page.goto('/settings/two-factor');

    await see(page, 'Confirm your password');
    await page.locator('[name="password"]').fill(auth.PASSWORD);
    await page.getByTestId('confirm-password-button').click();
    await expectPath(page, '/settings/two-factor');
    await see(page, 'Manage your two-factor authentication settings');
    await see(page, 'Disabled');
    await page.getByText('Enable 2FA', { exact: true }).first().click();
    await see(page, 'Enable Two-Factor Authentication');
    await see(page, 'or, enter the code manually');

    const secret = decryptSerialized((await refresh(user)).two_factor_secret);

    // The key on screen is the one that was stored, which is the whole promise
    // of the QR code beside it.
    await expect(page.locator('input[readonly]')).toHaveValue(secret);

    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'Verify Authentication Code');
    await page.locator('#otp').fill(oneTimePassword(secret));
    await page.getByText('Confirm', { exact: true }).first().click();
    await see(page, 'Enabled');

    expect((await refresh(user)).two_factor_confirmed_at).not.toBeNull();

    const codesBefore = await twoFactorRecoveryCodesOf(user);

    // Recovery codes are the way back in when the phone is gone, so they have to
    // be readable and replaceable from this same screen.
    await page.locator('[aria-controls="recovery-codes-section"]').click();
    await see(page, 'Each recovery code can be used once');
    await expect(
        page.locator('#recovery-codes-section [role="listitem"]'),
    ).toHaveCount(8);
    await see(page, codesBefore[0]);

    // Regenerating replaces all eight, so the old first code leaving the screen
    // is what says the new list has arrived.
    await page.locator('button:has-text("Regenerate Codes")').click();
    await dontSee(page, codesBefore[0]);

    const codesAfter = await twoFactorRecoveryCodesOf(user);

    expect(codesAfter).toHaveLength(8);
    expect(codesAfter).not.toEqual(codesBefore);

    await see(page, codesAfter[0]);
});

test('challenges a two-factor user at login and takes a recovery code', async ({
    page,
}) => {
    const [user, secret] = await userWithConfirmedTwoFactorForBrowser();

    await page.goto('/login');

    await auth.signIn(page, user);

    await expectPath(page, '/two-factor-challenge');
    await see(page, 'Authentication Code');
    await page.locator('[name="code"]').fill('000000');
    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'The provided two factor authentication code was invalid');
    await expectPath(page, '/two-factor-challenge');

    // Reloaded rather than retyped: the rejected digits stay in the six slots
    // after the error, because the form's `resetOnError` clears Inertia's data
    // and not the page's own `code` state. Described in the pull request.
    await page.goto('/two-factor-challenge');
    await page.locator('[name="code"]').fill(oneTimePassword(secret));
    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'Dashboard');
    await expectPath(page, '/dashboard');

    await auth.signOut(page);

    await page.goto('/login');

    await auth.signIn(page, user);

    await see(page, 'Authentication Code');
    await page
        .getByText('login using a recovery code', { exact: true })
        .first()
        .click();
    await see(page, 'emergency recovery codes');
    await page.locator('[name="recovery_code"]').fill('aaaaaaaaaa-bbbbbbbbbb');
    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'Dashboard');
    await expectPath(page, '/dashboard');

    // The app swaps a used code for a fresh one rather than shortening the list,
    // so what proves it was spent is that it is no longer there.
    expect(await twoFactorRecoveryCodesOf(user)).toHaveLength(2);
    expect(await twoFactorRecoveryCodesOf(user)).not.toContain(
        'aaaaaaaaaa-bbbbbbbbbb',
    );
    expect(await twoFactorRecoveryCodesOf(user)).toContain(
        'cccccccccc-dddddddddd',
    );
});

test('disables two-factor so the password alone signs in again', async ({
    page,
}) => {
    const [user] = await userWithConfirmedTwoFactorForBrowser();

    await page.goto('/login');

    await auth.signIn(page, user);

    // Straight past the challenge with a recovery code; getting in is not what
    // this test is about.
    await see(page, 'Authentication Code');
    await page
        .getByText('login using a recovery code', { exact: true })
        .first()
        .click();
    await page.locator('[name="recovery_code"]').fill('aaaaaaaaaa-bbbbbbbbbb');
    await page.getByText('Continue', { exact: true }).first().click();
    await see(page, 'Dashboard');
    await requestsSettled();

    await page.goto('/settings/two-factor');

    await see(page, 'Confirm your password');
    await page.locator('[name="password"]').fill(auth.PASSWORD);
    await page.getByTestId('confirm-password-button').click();
    await see(page, 'Manage your two-factor authentication settings');
    await see(page, 'Enabled');
    await page.getByText('Disable 2FA', { exact: true }).first().click();
    await see(page, 'When you enable two-factor authentication');
    await see(page, 'Disabled');

    expect((await refresh(user)).two_factor_confirmed_at).toBeNull();

    await auth.signOut(page);

    await auth.signInAndOpenDashboard(page, user);
    await expectPath(page, '/dashboard');
});
