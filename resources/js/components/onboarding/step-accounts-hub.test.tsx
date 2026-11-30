import { CreatedAccount } from '@/hooks/use-onboarding-state';
import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { StepAccountsHub, type ExistingAccount } from './step-accounts-hub';

vi.mock('@/lib/posthog', () => ({
    captureEvent: vi.fn(),
    registerProperties: vi.fn(),
    unregisterProperty: vi.fn(),
}));

import { pageProps } from '@/lib/onboarding-page-props';

vi.mock('@/lib/pwa', () => ({
    isInstalledPwa: () => false,
    detectMobilePlatform: () => null,
}));

vi.mock('@inertiajs/react', () => ({
    usePage: () => ({ props: pageProps }),
}));

vi.mock('@/components/accounts/account-form', () => ({
    AccountForm: () => <div data-testid="account-form" />,
}));

// The price sits inside the connect row. It no longer says a plan is chosen at
// the end of onboarding, because it is not: the row leads to the gate.
const PLAN_NOTICE = /^Standard plan, from\s*€/;

function existingAccount(
    overrides: Partial<ExistingAccount> & Pick<ExistingAccount, 'id' | 'name'>,
): ExistingAccount {
    return {
        type: 'checking',
        currency_code: 'EUR',
        iban_tail: null,
        bank_id: 'bank-1',
        banking_connection_id: null,
        bank: { id: 'bank-1', name: 'BBVA', logo: null },
        ...overrides,
    };
}

function createdAccount(
    overrides: Partial<CreatedAccount> & Pick<CreatedAccount, 'id' | 'name'>,
): CreatedAccount {
    return {
        type: 'checking',
        currencyCode: 'EUR',
        bankName: 'BBVA',
        ...overrides,
    };
}

function renderHub(props: Partial<Parameters<typeof StepAccountsHub>[0]> = {}) {
    render(
        <StepAccountsHub
            banks={[]}
            isFirstAccount={false}
            onAccountCreated={vi.fn()}
            {...props}
        />,
    );
}

describe('StepAccountsHub', () => {
    beforeEach(() => {
        pageProps.auth.hasProPlan = false;
        pageProps.openBankingEnabled = true;
    });

    it('asks for the first account with both ways in and no list', () => {
        renderHub({ isFirstAccount: true });

        expect(screen.getByText('Connect a bank')).toBeInTheDocument();
        expect(screen.getByText('Add one myself')).toBeInTheDocument();
        expect(screen.queryByText('Usually missed')).not.toBeInTheDocument();
    });

    it('counts the accounts in and asks for what open banking never returns', () => {
        renderHub({
            existingAccounts: [
                existingAccount({
                    id: 'a1',
                    name: 'Cuenta Nómina',
                    banking_connection_id: 'connection-1',
                }),
                existingAccount({
                    id: 'a2',
                    name: 'Tarjeta Crédito',
                    type: 'credit_card',
                    banking_connection_id: 'connection-1',
                }),
            ],
        });

        expect(screen.getByText("2 in. What's missing?")).toBeInTheDocument();
        expect(screen.getByText('BBVA · syncing daily')).toBeInTheDocument();
        expect(screen.getByText('A mortgage or a loan')).toBeInTheDocument();
        expect(screen.getByText('A pension or a broker')).toBeInTheDocument();
        expect(screen.getByText('Another bank')).toBeInTheDocument();
    });

    // A self-hosted install can ship without EnableBanking credentials. The bank
    // is then the one thing on offer that cannot be delivered — the brokers
    // authenticate with their own API key and are untouched.
    it('offers the broker instead of the bank when open banking is off', () => {
        pageProps.openBankingEnabled = false;

        renderHub({ isFirstAccount: true });

        expect(screen.queryByText('Connect a bank')).not.toBeInTheDocument();
        expect(screen.getByText('Connect a broker')).toBeInTheDocument();
        expect(screen.getByText('Add one myself')).toBeInTheDocument();
    });

    it('sends the bank row to the manual form when open banking is off', () => {
        pageProps.openBankingEnabled = false;
        pageProps.auth.hasProPlan = true;

        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Nómina' })],
        });

        expect(screen.getByText('A pension or a broker')).toBeInTheDocument();
        expect(screen.getByText('Another bank, by hand')).toBeInTheDocument();

        fireEvent.click(screen.getByText('Another bank, by hand'));

        expect(screen.getByTestId('account-form')).toBeInTheDocument();
    });

    // A Spanish bank routinely returns the holder's name for every account, so
    // BBVA's seven came back as seven identical rows reading "Checking · EUR".
    // The mapping screen tells them apart with the IBAN tail; so does this.
    it('tells two identically named connected accounts apart by their IBAN', () => {
        renderHub({
            existingAccounts: [
                existingAccount({
                    id: 'a1',
                    name: 'Nombre Apellido1 Apellido2',
                    iban_tail: '0191',
                    banking_connection_id: 'connection-1',
                }),
                existingAccount({
                    id: 'a2',
                    name: 'Nombre Apellido1 Apellido2',
                    iban_tail: '4417',
                    banking_connection_id: 'connection-1',
                }),
            ],
        });

        expect(
            screen.getByText('Checking · EUR · •••• 0191'),
        ).toBeInTheDocument();
        expect(
            screen.getByText('Checking · EUR · •••• 4417'),
        ).toBeInTheDocument();
    });

    // The empty state offers this outright; the populated one used to hide it
    // behind the row labelled "A mortgage or a loan".
    it('keeps a plain way to the manual form once an account is in', () => {
        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        fireEvent.click(screen.getByText('Add one myself'));

        expect(screen.getByTestId('account-form')).toBeInTheDocument();
    });

    // The step polls for accounts finalized in another browser while the user
    // adds more here, so the same account arrives down both routes. Counting it
    // twice would make the hub claim more than the user has.
    it('lists an account once when it arrives as both created and existing', () => {
        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
            createdAccounts: [createdAccount({ id: 'a1', name: 'Savings' })],
        });

        expect(screen.getByText("1 in. What's missing?")).toBeInTheDocument();
        expect(screen.getAllByText('Savings')).toHaveLength(1);
    });

    // A bank keeps itself current; an account typed in by hand does not, and
    // saying otherwise promises a sync that will never happen.
    it('promises no syncing for a bank whose accounts were all added by hand', () => {
        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        expect(screen.getByText('BBVA')).toBeInTheDocument();
        expect(
            screen.queryByText('BBVA · syncing daily'),
        ).not.toBeInTheDocument();
    });

    // A free signup is never offered a bank, so the one suggestion that needs
    // a token goes, and the one that leads somewhere manual stays — saying so.
    it('leaves a free signup only the suggestions it can act on', () => {
        renderHub({
            signupPlan: 'free',
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        expect(screen.getByText('A mortgage or a loan')).toBeInTheDocument();
        expect(screen.getByText('Another bank, by hand')).toBeInTheDocument();
        expect(
            screen.queryByText('A pension or a broker'),
        ).not.toBeInTheDocument();
    });

    // The row opens the manual form for a free signup, so a title promising a
    // bank picker was promising one that never arrives.
    it('says the free signup is typing the bank in, not connecting it', () => {
        renderHub({
            signupPlan: 'free',
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        expect(screen.queryByText('Another bank')).not.toBeInTheDocument();

        fireEvent.click(screen.getByText('Another bank, by hand'));

        expect(screen.getByTestId('account-form')).toBeInTheDocument();
    });

    // The free card gets neither a bank nor a broker key, so the line under
    // the title must name only the hand-made and file ways in.
    it('tells a free signup where the rest comes from without a bank or a key', () => {
        renderHub({
            signupPlan: 'free',
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        expect(
            screen.getByText(
                'Add the rest by hand or from a file. Mortgages and pensions are the ones people skip — and that is where most of your money sits.',
            ),
        ).toBeInTheDocument();
        expect(
            screen.queryByText(/come from the bank/),
        ).not.toBeInTheDocument();
        expect(screen.queryByText(/their own key/)).not.toBeInTheDocument();
    });

    it('says cards come from the bank when a bank is offered', () => {
        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        expect(
            screen.getByText(/^Current accounts and cards come from the bank/),
        ).toBeInTheDocument();
    });

    it('drops the bank from the line when open banking is off', () => {
        pageProps.openBankingEnabled = false;

        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        expect(
            screen.getByText(/^Brokers connect with their own key/),
        ).toBeInTheDocument();
    });

    it('comes back to the hub from the manual form rather than out of the step', () => {
        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        fireEvent.click(screen.getByText('A mortgage or a loan'));
        expect(screen.getByTestId('account-form')).toBeInTheDocument();

        fireEvent.click(screen.getByText('Back'));
        expect(screen.getByText("1 in. What's missing?")).toBeInTheDocument();
    });

    // The whole point of that row sitting under "usually missed" rather than
    // next to the manual form: a broker is connected, not typed in.
    it('takes the pension row to the brokers, not to the manual form', () => {
        pageProps.auth.hasProPlan = true;

        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        fireEvent.click(screen.getByText('A pension or a broker'));

        expect(screen.getByText('Which broker or fund?')).toBeInTheDocument();
        expect(screen.getByText('Indexa Capital')).toBeInTheDocument();
        expect(screen.queryByTestId('account-form')).not.toBeInTheDocument();

        fireEvent.click(screen.getByText('Back'));
        expect(screen.getByText("1 in. What's missing?")).toBeInTheDocument();
    });

    it('ends the step only when the user says there is nothing left', () => {
        const onContinue = vi.fn();

        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
            onContinue,
        });

        fireEvent.click(screen.getByText("That's everything — continue"));

        expect(onContinue).toHaveBeenCalledOnce();
    });
});

describe('StepAccountsHub plan intent', () => {
    beforeEach(() => {
        pageProps.auth.hasProPlan = false;
    });

    // The free signup used to land on the bare form, and whoever held a bank
    // export had to guess that "Add one myself" led to a file.
    it('offers a free signup the bank file and the form, and no connection', () => {
        renderHub({ isFirstAccount: true, signupPlan: 'free' });

        expect(screen.queryByText('Connect a bank')).not.toBeInTheDocument();
        expect(screen.queryByText('Connect a broker')).not.toBeInTheDocument();
        expect(
            screen.getByText('Import a CSV or Excel from my bank'),
        ).toBeInTheDocument();
        expect(screen.getByText('Add one myself')).toBeInTheDocument();
    });

    it('opens the account form for the file, with no plan gate in front', () => {
        renderHub({ isFirstAccount: true });

        fireEvent.click(screen.getByText('Import a CSV or Excel from my bank'));

        expect(
            screen.getByText('Which account is the file from?'),
        ).toBeInTheDocument();
        expect(screen.getByText('Continue to the file')).toBeInTheDocument();
    });

    it('keeps the bank file on offer once accounts are in', () => {
        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Nómina' })],
        });

        expect(
            screen.getByText('Import a CSV or Excel from my bank'),
        ).toBeInTheDocument();
    });

    it('quotes no price to someone who already has the plan', () => {
        pageProps.auth.hasProPlan = true;

        renderHub({ isFirstAccount: true });

        expect(screen.getByText('Connect a bank')).toBeInTheDocument();
        expect(screen.queryByText(PLAN_NOTICE)).not.toBeInTheDocument();
    });

    it('keeps the bank row and the price for a signup with no plan yet', () => {
        renderHub({ isFirstAccount: true });

        expect(screen.getByText('Connect a bank')).toBeInTheDocument();
        expect(screen.getByText(PLAN_NOTICE)).toBeInTheDocument();
    });

    // A resumed signup lands straight on the hub with a list, so it may be the
    // first screen where a bank is offered at all — the disclosure has to be
    // on it, and on one row rather than under all three.
    it('discloses the plan once on a hub that already has accounts', () => {
        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        expect(screen.getAllByText(PLAN_NOTICE)).toHaveLength(1);
    });
});

/**
 * A bank connection is billable from the moment it is authorized, so the plan
 * comes first and the picker after. The endpoints behind the picker refuse an
 * unsubscribed user anyway; the gate is where that refusal becomes an offer.
 */
describe('StepAccountsHub bank gate', () => {
    beforeEach(() => {
        pageProps.auth.hasProPlan = false;
    });

    it('sells the plan before it shows a single bank', () => {
        renderHub({ isFirstAccount: true });

        fireEvent.click(screen.getByText('Connect a bank'));

        expect(
            screen.getByText('Connecting a bank needs Standard'),
        ).toBeInTheDocument();
        // The disclosure that lets the consent ride along with the charge.
        expect(
            screen.getByText('Automatic sorting comes on with it'),
        ).toBeInTheDocument();
        expect(screen.getByText(/^Free for 14 days/)).toBeInTheDocument();
    });

    it('opens the bank picker directly once there is a plan', () => {
        pageProps.auth.hasProPlan = true;

        renderHub({ isFirstAccount: true });

        fireEvent.click(screen.getByText('Connect a bank'));

        expect(
            screen.queryByText('Connecting a bank needs Standard'),
        ).not.toBeInTheDocument();
    });

    // A pension or a crypto portfolio is not a bank, but the endpoint behind it
    // is gated identically, so the offer has to come up there too — and name
    // what the user actually pressed.
    it('gates the broker route as well, with the right noun', () => {
        renderHub({
            existingAccounts: [existingAccount({ id: 'a1', name: 'Savings' })],
        });

        fireEvent.click(screen.getByText('A pension or a broker'));

        expect(
            screen.getByText('Connecting a broker needs Standard'),
        ).toBeInTheDocument();
        expect(screen.queryByText('Indexa Capital')).not.toBeInTheDocument();
    });

    // Declining is not a dead end: the manual form is the free way to add the
    // same account, and it is where the gate's own button says it goes.
    it('drops the user into the manual form when they decline', () => {
        renderHub({ isFirstAccount: true });

        fireEvent.click(screen.getByText('Connect a bank'));
        fireEvent.click(screen.getByTestId('decline-gate'));

        expect(screen.getByTestId('account-form')).toBeInTheDocument();
    });
});
