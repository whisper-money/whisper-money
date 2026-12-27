import {
    createAccount,
    createBank,
    createBankingConnection,
    createUser,
    loginAs,
    screenshot,
    see,
    test,
} from '../support';

/**
 * Step 6 once something is in it, captured at phone width. The empty hub is
 * asserted by onboarding-flow.spec.ts's deep-link test.
 */
test('captures the hub asking for what the bank never returns', async ({
    page,
}) => {
    const user = await createUser({ onboarded_at: null, currency_code: 'EUR' });

    const bank = await createBank({ name: 'BBVA' });
    const connection = await createBankingConnection({ user_id: user.id });

    for (const [name, type] of [
        ['Cuenta Nómina', 'checking'],
        ['Tarjeta Crédito', 'credit_card'],
        ['Cuenta Ahorro', 'savings'],
    ]) {
        await createAccount({
            user_id: user.id,
            bank_id: bank.id,
            banking_connection_id: connection.id,
            name: name,
            type: type,
            currency_code: 'EUR',
        });
    }

    await loginAs(page, user);

    await page.setViewportSize({ width: 430, height: 932 });
    await page.goto('/onboarding?step=create-account');
    await see(page, "3 in. What's missing?");
    await see(page, 'BBVA · syncing daily');
    await see(page, 'Usually missed');
    await see(page, 'A mortgage or a loan');
    await see(page, 'A pension or a broker');
    await see(page, 'Another bank');
    await screenshot(page, 'onboarding-accounts-full');
});
