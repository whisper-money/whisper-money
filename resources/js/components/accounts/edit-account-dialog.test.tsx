import type { Account, LoanDetail, RealEstateDetail } from '@/types/account';
import { router } from '@inertiajs/react';
import {
    act,
    fireEvent,
    render,
    screen,
    waitFor,
    within,
} from '@testing-library/react';
import { useEffect } from 'react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { AccountFormData } from './account-form';
import {
    EditAccountDialog,
    type EditableAccount,
    type EditAccountTab,
} from './edit-account-dialog';

type VisitCallbacks = {
    onSuccess?: () => void;
    onError?: (errors: Record<string, string>) => void;
    onFinish?: () => void;
};

/** What each PATCH answers, by URL; unlisted ones succeed. */
const visitErrors = new Map<string, Record<string, string>>();

vi.mock('@inertiajs/react', () => ({
    router: {
        patch: vi.fn(
            (url: string, _data: unknown, callbacks: VisitCallbacks) => {
                const errors = visitErrors.get(url);
                if (errors) {
                    callbacks.onError?.(errors);
                } else {
                    callbacks.onSuccess?.();
                }
                callbacks.onFinish?.();
            },
        ),
        visit: vi.fn(),
    },
    usePage: () => ({ props: { locale: 'en' } }),
}));

vi.mock('@/hooks/use-mobile', () => ({ useIsMobile: () => false }));

vi.mock('@/actions/App/Http/Controllers/Settings/AccountController', () => ({
    update: { url: (id: string) => `/settings/accounts/${id}` },
}));

vi.mock('@/actions/App/Http/Controllers/Settings/BankController', () => ({
    store: { url: () => '/settings/banks' },
}));

vi.mock('@/actions/App/Http/Controllers/RealEstateDetailController', () => ({
    update: { url: (id: string) => `/accounts/${id}/real-estate-detail` },
}));

vi.mock('@/actions/App/Http/Controllers/LoanDetailController', () => ({
    update: { url: (id: string) => `/accounts/${id}/loan-detail` },
}));

/**
 * The account form reports what it holds on mount, like the real one, and
 * offers a way to rename the account.
 */
vi.mock('./account-form', () => ({
    AccountForm: ({
        initialValues,
        onChange,
        errors,
    }: {
        initialValues: {
            displayName: string;
            bank: { id: string } | null;
            type: AccountFormData['type'];
            currencyCode: AccountFormData['currencyCode'];
        };
        onChange: (data: AccountFormData) => void;
        errors?: Record<string, string>;
    }) => {
        const data: AccountFormData = {
            displayName: initialValues.displayName,
            bankId: initialValues.bank?.id ?? null,
            type: initialValues.type,
            currencyCode: initialValues.currencyCode,
            customBank: null,
            balance: null,
            investedAmount: null,
            realEstate: null,
            loan: null,
            creditLimit: null,
        };

        useEffect(() => {
            onChange(data);
            // eslint-disable-next-line react-hooks/exhaustive-deps
        }, []);

        return (
            <div data-testid="account-form">
                <button
                    type="button"
                    onClick={() =>
                        onChange({ ...data, displayName: 'Renamed' })
                    }
                >
                    Rename
                </button>
                {errors?.name && <p>{errors.name}</p>}
            </div>
        );
    },
}));

vi.mock('./delete-account-dialog', () => ({
    DeleteAccountDialog: ({
        open,
        redirectTo,
    }: {
        open: boolean;
        redirectTo?: string;
    }) =>
        open ? (
            <div
                data-testid="delete-account-dialog"
                data-redirect-to={redirectTo}
            >
                Delete Account confirmation
            </div>
        ) : null,
}));

function makeAccount(): Account {
    return {
        id: 'account-1',
        name: 'Checking',
        bank: {
            id: 'bank-1',
            user_id: null,
            name: 'Test Bank',
            logo: null,
        },
        type: 'checking',
        currency_code: 'USD',
        banking_connection_id: null,
        external_account_id: null,
        linked_at: null,
    };
}

const mortgageTerms: LoanDetail = {
    id: 'loan-detail-1',
    annual_interest_rate: '2.100',
    loan_term_months: 360,
    start_date: '2019-03-14',
    original_amount: 19600000,
    monthly_payment: 73500,
    remaining_months: 280,
};

const otherLoan = {
    ...makeAccount(),
    id: 'loan-2',
    name: 'Car loan',
    bank: null,
    type: 'loan' as const,
    loan_detail: {
        ...mortgageTerms,
        id: 'loan-detail-2',
        loan_term_months: 60,
    },
};

const mortgage = {
    ...makeAccount(),
    id: 'loan-1',
    name: 'Mortgage',
    bank: null,
    type: 'loan' as const,
    loan_detail: mortgageTerms,
};

const propertyDetail: RealEstateDetail = {
    id: 'detail-1',
    property_type: 'residential',
    address: 'Main St 1',
    purchase_price: 24500000,
    purchase_date: '2019-03-14',
    area_value: '86',
    area_unit: 'sqm',
    notes: null,
    revaluation_percentage: 2.5,
    linked_loan_account_id: 'loan-1',
    linked_loan_account: mortgage,
    current_market_value: null,
    current_loan_balance: null,
};

function makeProperty(overrides: Partial<EditableAccount> = {}) {
    return {
        ...makeAccount(),
        name: 'Flat',
        bank: null,
        type: 'real_estate' as const,
        currency_code: 'EUR' as const,
        real_estate_detail: propertyDetail,
        loan_detail: mortgageTerms,
        available_loan_accounts: [mortgage, otherLoan],
        linked_loan_account: mortgage,
        ...overrides,
    };
}

function renderDialog(
    account: EditableAccount,
    initialTab?: EditAccountTab,
    onOpenChange = vi.fn(),
) {
    render(
        <EditAccountDialog
            account={account}
            open={true}
            onOpenChange={onOpenChange}
            initialTab={initialTab}
            deleteRedirectTo="/accounts"
        />,
    );

    return { onOpenChange };
}

function patchedUrls() {
    return vi.mocked(router.patch).mock.calls.map(([url]) => url);
}

function patchedData(url: string) {
    return vi
        .mocked(router.patch)
        .mock.calls.find(([called]) => called === url)?.[1];
}

describe('EditAccountDialog', () => {
    beforeEach(() => {
        visitErrors.clear();
        vi.mocked(router.patch).mockClear();
    });

    it('shows account deletion inside edit modal with confirmation dialog', () => {
        renderDialog(makeAccount());

        fireEvent.click(screen.getByRole('button', { name: 'Delete account' }));

        expect(
            screen.getByTestId('delete-account-dialog').textContent,
        ).toContain('Delete Account confirmation');
        expect(
            screen
                .getByTestId('delete-account-dialog')
                .getAttribute('data-redirect-to'),
        ).toBe('/accounts');
    });

    it('hides account deletion when no delete redirect is provided', () => {
        render(
            <EditAccountDialog
                account={makeAccount()}
                open={true}
                onOpenChange={vi.fn()}
            />,
        );

        expect(
            screen.queryByRole('button', { name: 'Delete account' }),
        ).toBeNull();
    });

    it('shows a plain account form without tabs for a checking account', () => {
        renderDialog(makeAccount());

        expect(screen.queryByRole('tablist')).toBeNull();
        expect(screen.getByTestId('account-form')).toBeInTheDocument();
    });

    it('gives a property account, property and mortgage tabs', () => {
        renderDialog(makeProperty());

        const tabs = within(screen.getByRole('tablist')).getAllByRole('tab');
        expect(tabs.map((tab) => tab.textContent)).toEqual([
            'Account',
            'Property',
            'Mortgage',
        ]);
        expect(tabs[0]).toHaveAttribute('aria-selected', 'true');
    });

    it('gives a loan account and loan tabs', () => {
        renderDialog({ ...mortgage });

        expect(
            within(screen.getByRole('tablist'))
                .getAllByRole('tab')
                .map((tab) => tab.textContent),
        ).toEqual(['Account', 'Loan']);
    });

    it('opens on the tab it is asked for', () => {
        renderDialog(makeProperty(), 'property');

        expect(screen.getByRole('tab', { name: 'Property' })).toHaveAttribute(
            'aria-selected',
            'true',
        );
        expect(screen.getByRole('tabpanel')).toHaveAttribute(
            'aria-labelledby',
            screen.getByRole('tab', { name: 'Property' }).id,
        );
        expect(screen.getByLabelText('Address')).toHaveValue('Main St 1');
    });

    it('opens on the account tab when the type has no such tab', () => {
        renderDialog(makeAccount(), 'property');

        expect(screen.getByTestId('account-form')).toBeInTheDocument();
    });

    it('moves between tabs with the arrow keys', () => {
        renderDialog(makeProperty());

        fireEvent.keyDown(screen.getByRole('tab', { name: 'Account' }), {
            key: 'ArrowRight',
        });

        expect(screen.getByRole('tab', { name: 'Property' })).toHaveAttribute(
            'aria-selected',
            'true',
        );
        expect(screen.getByRole('tab', { name: 'Property' })).toHaveFocus();
    });

    it('keeps a tab draft while visiting another tab and marks it unsaved', () => {
        renderDialog(makeProperty(), 'property');

        fireEvent.change(screen.getByLabelText('Address'), {
            target: { value: 'Elm St 2' },
        });
        fireEvent.click(screen.getByRole('tab', { name: 'Account' }));
        fireEvent.click(screen.getByRole('tab', { name: /Property/ }));

        expect(screen.getByLabelText('Address')).toHaveValue('Elm St 2');
        expect(
            within(screen.getByRole('tab', { name: /Property/ })).getByText(
                'Unsaved changes',
            ),
        ).toBeInTheDocument();
        expect(screen.getByText('Changes in 1 tab')).toBeInTheDocument();
    });

    it('shows the linked mortgage selector and its terms on the mortgage tab', () => {
        renderDialog(makeProperty(), 'loan');

        expect(
            screen.getByLabelText('Linked Mortgage / Loan'),
        ).toHaveTextContent('Mortgage');
        expect(screen.getByLabelText('Loan Term (months)')).toHaveValue(360);
    });

    it('shows only the selector and a hint on a property with no mortgage', () => {
        renderDialog(
            makeProperty({
                real_estate_detail: {
                    ...propertyDetail,
                    linked_loan_account_id: null,
                    linked_loan_account: null,
                },
                loan_detail: null,
            }),
            'loan',
        );

        expect(screen.getByLabelText('Linked Mortgage / Loan')).toBeVisible();
        expect(screen.queryByLabelText('Loan Term (months)')).toBeNull();
        expect(
            screen.getByText(
                'Pick the loan that pays for this property to see and edit its terms here.',
            ),
        ).toBeInTheDocument();
    });

    it('closes without a request when nothing changed', () => {
        const { onOpenChange } = renderDialog(makeProperty());

        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        expect(router.patch).not.toHaveBeenCalled();
        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it('sends only the tabs with changes', async () => {
        const { onOpenChange } = renderDialog(makeProperty(), 'loan');

        fireEvent.change(screen.getByLabelText('Loan Term (months)'), {
            target: { value: '300' },
        });
        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
        expect(patchedUrls()).toEqual(['/accounts/loan-1/loan-detail']);
        expect(patchedData('/accounts/loan-1/loan-detail')).toMatchObject({
            loan_term_months: '300',
            annual_interest_rate: '2.100',
        });
    });

    it('saves the account and the property one after the other', async () => {
        const { onOpenChange } = renderDialog(makeProperty(), 'property');

        fireEvent.change(screen.getByLabelText('Address'), {
            target: { value: 'Elm St 2' },
        });
        fireEvent.click(screen.getByRole('tab', { name: 'Account' }));
        fireEvent.click(screen.getByRole('button', { name: 'Rename' }));
        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
        expect(patchedUrls()).toEqual([
            '/settings/accounts/account-1',
            '/accounts/account-1/real-estate-detail',
        ]);
        expect(patchedData('/settings/accounts/account-1')).toMatchObject({
            name: 'Renamed',
            property_type: 'residential',
        });
        expect(
            patchedData('/accounts/account-1/real-estate-detail'),
        ).toMatchObject({ address: 'Elm St 2' });
        expect(
            patchedData('/accounts/account-1/real-estate-detail'),
        ).not.toHaveProperty('linked_loan_account_id');
    });

    it('links another loan through the property and edits that loan terms', async () => {
        renderDialog(makeProperty(), 'loan');

        fireEvent.click(screen.getByLabelText('Linked Mortgage / Loan'));
        fireEvent.click(
            await screen.findByRole('option', { name: 'Car loan' }),
        );

        // The picked loan's own saved terms, not the previous mortgage's.
        expect(screen.getByLabelText('Loan Term (months)')).toHaveValue(60);

        fireEvent.change(screen.getByLabelText('Loan Term (months)'), {
            target: { value: '72' },
        });
        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        await waitFor(() => expect(patchedUrls()).toHaveLength(2));
        expect(patchedUrls()).toEqual([
            '/accounts/account-1/real-estate-detail',
            '/accounts/loan-2/loan-detail',
        ]);
        expect(patchedData('/accounts/account-1/real-estate-detail')).toEqual({
            linked_loan_account_id: 'loan-2',
        });
    });

    it('stops at the failing tab, shows its errors there and stays open', async () => {
        visitErrors.set('/accounts/loan-1/loan-detail', {
            loan_term_months: 'The loan term may not be greater than 600.',
        });
        const { onOpenChange } = renderDialog(makeProperty(), 'loan');

        fireEvent.change(screen.getByLabelText('Loan Term (months)'), {
            target: { value: '900' },
        });
        fireEvent.click(screen.getByRole('tab', { name: /Property/ }));
        fireEvent.change(screen.getByLabelText('Address'), {
            target: { value: 'Elm St 2' },
        });
        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        expect(
            await screen.findByText(
                'The loan term may not be greater than 600.',
            ),
        ).toBeInTheDocument();
        expect(screen.getByRole('tab', { name: /Mortgage/ })).toHaveAttribute(
            'aria-selected',
            'true',
        );
        expect(
            within(screen.getByRole('tab', { name: /Mortgage/ })).getByText(
                'Has errors',
            ),
        ).toBeInTheDocument();
        expect(onOpenChange).not.toHaveBeenCalledWith(false);

        // The property part landed, so a retry only sends what failed.
        expect(
            within(screen.getByRole('tab', { name: /Property/ })).queryByText(
                'Unsaved changes',
            ),
        ).toBeNull();

        vi.mocked(router.patch).mockClear();
        visitErrors.clear();
        await act(async () => {
            fireEvent.click(screen.getByRole('button', { name: 'Save' }));
        });

        expect(patchedUrls()).toEqual(['/accounts/loan-1/loan-detail']);
        expect(onOpenChange).toHaveBeenCalledWith(false);
    });

    it('keeps an account tab draft after a visit to another tab', async () => {
        const { onOpenChange } = renderDialog(makeProperty());

        fireEvent.click(screen.getByRole('button', { name: 'Rename' }));
        fireEvent.click(screen.getByRole('tab', { name: /Property/ }));
        fireEvent.click(screen.getByRole('tab', { name: /Account/ }));
        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
        expect(patchedData('/settings/accounts/account-1')).toMatchObject({
            name: 'Renamed',
        });
    });

    it('says what failed when the failing tab has no field for it', async () => {
        visitErrors.set('/settings/accounts/account-1', {
            property_type: 'The property type field is required.',
        });
        renderDialog(makeProperty(), 'property');

        fireEvent.click(screen.getByRole('tab', { name: 'Account' }));
        fireEvent.click(screen.getByRole('button', { name: 'Rename' }));
        fireEvent.click(screen.getByRole('button', { name: 'Save' }));

        expect(
            await screen.findByText('The property type field is required.'),
        ).toBeInTheDocument();
    });

    it('offers the current mortgage even when it is archived', () => {
        renderDialog(
            makeProperty({ available_loan_accounts: [otherLoan] }),
            'loan',
        );

        expect(
            screen.getByLabelText('Linked Mortgage / Loan'),
        ).toHaveTextContent('Mortgage');
        expect(screen.getByLabelText('Loan Term (months)')).toHaveValue(360);
    });

    it('keeps delete account on the account tab only', () => {
        renderDialog(makeProperty());

        expect(
            screen.getByRole('button', { name: 'Delete account' }),
        ).toBeInTheDocument();

        fireEvent.click(screen.getByRole('tab', { name: 'Property' }));

        expect(
            screen.queryByRole('button', { name: 'Delete account' }),
        ).toBeNull();
        expect(screen.getByText('No changes')).toBeInTheDocument();
    });
});
