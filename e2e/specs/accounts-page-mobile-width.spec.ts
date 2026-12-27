import {
    createAccount,
    createAccountBalance,
    createRealEstateDetail,
    createUser,
    expect,
    iPhoneSE,
    loginAs,
    see,
    test,
} from '../support';

test.describe(() => {
    test.use(iPhoneSE);

    test('does not scroll horizontally on a small phone', async ({ page }) => {
        const user = await createUser({}, 'onboarded');

        // Real estate accounts carry the longest action label ("Update market
        // value"), so their card is the first one to outgrow a phone viewport.
        const account = await createAccount({
            user_id: user.id,
            bank_id: null,
            name: 'Beach Condo',
            type: 'real_estate',
            currency_code: 'EUR',
        });

        await createRealEstateDetail({
            account_id: account.id,
            linked_loan_account_id: null,
        });

        await createAccountBalance({
            account_id: account.id,
            balance_date: '2024-01-01',
            balance: 30000000,
        });

        await loginAs(page, user);

        // 320px wide: the narrowest phone the app has to fit, and the width where
        // every translation has to fit rather than get lucky.
        await page.goto('/accounts');

        // accountMetrics is a deferred prop, so the cards render as skeletons
        // first, and that state has its own width to get wrong. Waiting and
        // measuring in one evaluation keeps the metrics from landing in between.
        // The overflow shows up on the page's scroll container, not the document.
        const skeletonOverflow = Number(
            await page.evaluate(`    (async () => {
        const deadline = Date.now() + 3000;
        while (!document.querySelector('.animate-pulse') && Date.now() < deadline) {
            await new Promise((resolve) => setTimeout(resolve, 10));
        }

        const main = document.querySelector('[data-slot="sidebar-inset"]');

        return main.scrollWidth - main.clientWidth;
    })()`),
        );

        expect(skeletonOverflow).toBeLessThanOrEqual(0);

        await see(page, 'Update market value');

        const loadedOverflow = Number(
            await page.evaluate(`    (() => {
        const main = document.querySelector('[data-slot="sidebar-inset"]');

        return main.scrollWidth - main.clientWidth;
    })()`),
        );

        expect(loadedOverflow).toBeLessThanOrEqual(0);
    });
});
