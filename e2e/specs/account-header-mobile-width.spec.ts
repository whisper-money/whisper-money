import {
    createAccount,
    createAccountBalance,
    createRealEstateDetail,
    createUser,
    expect,
    iPhoneSE,
    loginAs,
    type Row,
    see,
    test,
} from '../support';

/**
 * Creates the account whose page is checked, with a balance so the chart and
 * every header action render. A mortgaged property gets its loan too.
 */
async function accountForHeaderWidthCheck(
    user: Row,
    type: string,
    withMortgage: boolean,
): Promise<Row> {
    const account = await createAccount({
        user_id: user.id,
        bank_id: null,
        name: 'Header Width Check',
        type: type,
        currency_code: 'EUR',
    });

    await createAccountBalance({
        account_id: account.id,
        balance_date: '2024-01-01',
        balance: 31200000,
    });

    if (withMortgage) {
        const loan = await createAccount({
            user_id: user.id,
            bank_id: null,
            name: 'Mortgage',
            type: 'loan',
            currency_code: 'EUR',
        });

        await createRealEstateDetail({
            account_id: account.id,
            linked_loan_account_id: loan.id,
        });

        await createAccountBalance({
            account_id: loan.id,
            balance_date: '2024-01-01',
            balance: 14825000,
        });
    }

    return account;
}

const ACCOUNT_TYPES: Record<string, [string, boolean]> = {
    checking: ['checking', false],
    savings: ['savings', false],
    investment: ['investment', false],
    retirement: ['retirement', false],
    others: ['others', false],
    'credit card': ['credit_card', false],
    loan: ['loan', false],
    property: ['real_estate', false],
    'mortgaged property': ['real_estate', true],
};

/**
 * An account's header actions sit in a row that has to fit a phone's width
 * next to "More options". A mortgaged property used to show two update
 * buttons side by side and a loan "Update owed amount" next to "Import owed
 * amounts", which pushed "More options" off the screen. Spanish has the
 * longest labels, so every account type is checked in both languages.
 */
test.describe(() => {
    test.use(iPhoneSE);

    for (const [name, [type, withMortgage]] of Object.entries(ACCOUNT_TYPES)) {
        for (const locale of ['en', 'es']) {
            test(`keeps the account header actions on a phone screen (${name}, ${locale})`, async ({
                page,
            }) => {
                const user = await createUser(
                    { locale: locale, currency_code: 'EUR' },
                    'onboarded',
                );

                const account = await accountForHeaderWidthCheck(
                    user,
                    type,
                    withMortgage,
                );

                await loginAs(page, user);

                await page.goto(`/accounts/${account.id}`);
                await see(page, 'Header Width Check');

                const offScreen = JSON.parse(
                    await page.evaluate(`    (() => {
        const main = document.querySelector('[data-slot="sidebar-inset"]');
        const menu = document.querySelector('[data-slot="page-header"] [data-test="more-options"]');
        const box = menu.getBoundingClientRect();

        return JSON.stringify({
            overflow: main.scrollWidth - main.clientWidth,
            menuRight: Math.ceil(box.right) - window.innerWidth,
        });
    })()`),
                );

                expect(offScreen.overflow).toBeLessThanOrEqual(0);
                expect(offScreen.menuRight).toBeLessThanOrEqual(0);
            });
        }
    }
});
