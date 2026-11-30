import { PrivacyModeProvider } from '@/contexts/privacy-mode-context';
import { router } from '@inertiajs/react';
import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { CreateSavingsGoalDialog } from './create-savings-goal-dialog';

const reload = vi.fn();
let props: Record<string, unknown> = {};

vi.mock('@inertiajs/react', () => ({
    router: {
        post: vi.fn(),
        reload: (...args: unknown[]) => reload(...args),
    },
    usePage: () => ({ props }),
}));

vi.mock('@/actions/App/Http/Controllers/SavingsGoalController', () => ({
    store: () => ({ url: '/savings-goals' }),
}));

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en' }));

function openMonthly() {
    render(
        <CreateSavingsGoalDialog
            open={true}
            onOpenChange={() => {}}
            currencyCode="EUR"
        />,
    );
    fireEvent.click(screen.getByText('Monthly (recurring)'));
}

describe('CreateSavingsGoalDialog', () => {
    beforeEach(() => {
        reload.mockClear();
        vi.mocked(router.post).mockClear();
        props = {};
    });

    it('asks for the auto-tag accounts once a monthly goal is picked', () => {
        openMonthly();

        expect(reload).toHaveBeenCalledWith({ only: ['autoTagAccounts'] });
    });

    it('leaves the auto-tag option off and says what it would do', () => {
        props = {
            autoTagAccounts: [
                { id: 'a1', name: 'Rainy day', bank: null, used_by: null },
            ],
        };

        openMonthly();

        expect(
            screen.getByRole('checkbox', {
                name: /Tag contributions automatically/,
            }),
        ).toHaveAttribute('aria-checked', 'false');
        expect(
            screen.getByText(/interest and refunds included/),
        ).toBeInTheDocument();
        expect(reload).not.toHaveBeenCalled();
    });

    it('picks a free account and marks the ones another goal already uses', () => {
        props = {
            autoTagAccounts: [
                { id: 'a1', name: 'Rainy day', bank: null, used_by: 'Fund' },
                { id: 'a2', name: 'Holidays', bank: null, used_by: null },
            ],
        };

        openMonthly();
        fireEvent.click(
            screen.getByRole('checkbox', {
                name: /Tag contributions automatically/,
            }),
        );

        expect(screen.getByRole('combobox')).toHaveTextContent('Holidays');
    });

    it('locks auto-tag and says why when no savings account is free', () => {
        props = {
            autoTagAccounts: [
                { id: 'a1', name: 'Rainy day', bank: null, used_by: 'Fund' },
            ],
        };

        openMonthly();

        expect(
            screen.getByRole('checkbox', {
                name: /Tag contributions automatically/,
            }),
        ).toBeDisabled();
        expect(
            screen.getByText(/There are no free savings accounts/),
        ).toBeInTheDocument();
    });

    it('says why when the space has no savings account at all', () => {
        props = { autoTagAccounts: [] };

        openMonthly();

        expect(
            screen.getByRole('checkbox', {
                name: /Tag contributions automatically/,
            }),
        ).toBeDisabled();
        expect(
            screen.getByText(/There are no savings accounts in this space/),
        ).toBeInTheDocument();
    });

    it('submits on the first click after typing the amount', () => {
        props = { autoTagAccounts: [] };

        openMonthly();
        fireEvent.change(screen.getByLabelText('Goal Name'), {
            target: { value: 'Rainy day' },
        });
        // Typed but never blurred: the button has to unlock from the typing.
        fireEvent.change(screen.getByLabelText('I want to save every month'), {
            target: { value: '300' },
        });
        const create = screen.getByRole('button', {
            name: 'Create Savings Goal',
        });

        expect(create).toBeEnabled();

        fireEvent.click(create);

        expect(router.post).toHaveBeenCalledTimes(1);
        expect(vi.mocked(router.post).mock.calls[0][1]).toMatchObject({
            monthly_target_amount: 30000,
            auto_tag: false,
            auto_tag_account_id: null,
        });
    });

    describe('a one-off goal', () => {
        function fillOneOff() {
            render(
                <PrivacyModeProvider>
                    <CreateSavingsGoalDialog
                        open={true}
                        onOpenChange={() => {}}
                        currencyCode="USD"
                    />
                </PrivacyModeProvider>,
            );
            fireEvent.change(screen.getByLabelText('Goal Name'), {
                target: { value: 'Holiday' },
            });
            fireEvent.change(screen.getByLabelText('Target Amount'), {
                target: { value: '5000' },
            });
            fireEvent.blur(screen.getByLabelText('Target Amount'));
            fireEvent.click(screen.getByRole('button', { name: 'Next' }));
        }

        const accounts = [
            {
                id: 'a1',
                name: 'Rainy day',
                bank: null,
                balance: 100,
                currency_code: 'USD',
                used_by: 'Fund',
            },
            {
                id: 'a2',
                name: 'High-yield savings',
                bank: { name: 'Ally' },
                balance: 2496000,
                currency_code: 'USD',
                used_by: null,
            },
        ];

        it('asks how we count what is saved before creating it', () => {
            props = { autoTagAccounts: accounts };

            fillOneOff();

            expect(
                screen.getByText('How do we count what you save?'),
            ).toBeInTheDocument();
            expect(
                screen.getByText('Step 2 of 2 · Holiday'),
            ).toBeInTheDocument();
            expect(router.post).not.toHaveBeenCalled();
        });

        it('counts from the first free savings account, without its balance', () => {
            props = { autoTagAccounts: accounts };

            fillOneOff();
            fireEvent.click(
                screen.getByRole('button', { name: 'Create goal' }),
            );

            expect(vi.mocked(router.post).mock.calls[0][1]).toMatchObject({
                name: 'Holiday',
                target_amount: 500000,
                auto_tag_account_id: 'a2',
                count_current_balance: false,
            });
        });

        it('counts today’s balance only when ticked', () => {
            props = { autoTagAccounts: accounts };

            fillOneOff();
            fireEvent.click(
                screen.getByRole('checkbox', {
                    name: /Count today’s balance as already saved/,
                }),
            );
            fireEvent.click(
                screen.getByRole('button', { name: 'Create goal' }),
            );

            expect(vi.mocked(router.post).mock.calls[0][1]).toMatchObject({
                auto_tag_account_id: 'a2',
                count_current_balance: true,
            });
        });

        it('falls back to tagged transactions without a free savings account', () => {
            props = { autoTagAccounts: [accounts[0]] };

            fillOneOff();

            expect(
                screen.getByRole('radio', { name: /An account I save into/ }),
            ).toBeDisabled();
            expect(
                screen.getByRole('radio', { name: /Transactions I mark/ }),
            ).toBeChecked();

            fireEvent.click(
                screen.getByRole('button', { name: 'Create goal' }),
            );

            expect(vi.mocked(router.post).mock.calls[0][1]).toMatchObject({
                auto_tag_account_id: null,
                count_current_balance: false,
            });
        });

        it('creates the goal with no account when deciding later', () => {
            props = { autoTagAccounts: accounts };

            fillOneOff();
            fireEvent.click(
                screen.getByRole('radio', { name: /I’ll decide later/ }),
            );
            fireEvent.click(
                screen.getByRole('button', { name: 'Create goal' }),
            );

            expect(vi.mocked(router.post).mock.calls[0][1]).toMatchObject({
                auto_tag_account_id: null,
            });
        });

        it('goes back to the details', () => {
            props = { autoTagAccounts: accounts };

            fillOneOff();
            fireEvent.click(screen.getByRole('button', { name: 'Back' }));

            expect(screen.getByLabelText('Goal Name')).toHaveValue('Holiday');
        });
    });
});
