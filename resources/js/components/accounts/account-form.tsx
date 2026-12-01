import InputError from '@/components/input-error';
import { AmountInput } from '@/components/ui/amount-input';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@/components/ui/select';
import { SharedData } from '@/types';
import {
    ACCOUNT_TYPES,
    Account,
    CurrencyOption,
    balanceTermCapitalized,
    formatAccountType,
    supportsInvestedAmount,
    type AccountType,
    type Bank,
    type CurrencyCode,
} from '@/types/account';
import { toLocalDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';
import { useCallback, useEffect, useRef, useState } from 'react';
import {
    LinkedLoanSelect,
    LoanTermsFields,
    PropertyFields,
    type LoanTermsData,
    type PropertyFieldsData,
} from './account-detail-fields';
import { BankCombobox } from './bank-combobox';
import { CustomBankData, CustomBankForm } from './custom-bank-form';

export interface RealEstateFormData extends PropertyFieldsData {
    linkedLoanAccountId: string | null;
}

export interface LoanFormData extends LoanTermsData {
    linkedRealEstateAccountId: string | null;
}

export interface AccountFormData {
    displayName: string;
    bankId: string | null;
    type: AccountType | null;
    currencyCode: CurrencyCode | null;
    customBank: CustomBankData | null;
    balance: number | null;
    investedAmount: number | null;
    realEstate: RealEstateFormData | null;
    loan: LoanFormData | null;
    /** Minor units; only on a new credit card. */
    creditLimit: number | null;
}

interface AccountFormProps {
    initialValues?: {
        displayName: string;
        bank: Bank | null;
        type: AccountType;
        currencyCode: CurrencyCode;
        loan?: LoanFormData | null;
        realEstate?: RealEstateFormData | null;
    };
    forceAccountType?: AccountType;
    hiddenAccountTypes?: AccountType[];
    availableLoanAccounts?: Account[];
    usePrimaryCurrenciesOnly?: boolean;
    isConnected?: boolean;
    /**
     * Only the name and the balance: the account is a checking one in the
     * user's currency, and the rest can be changed later. The currency is
     * still asked when the user's own is not on offer. Turning it off keeps
     * whatever was typed.
     */
    compact?: boolean;
    /**
     * The account is about to be filled from the bank's own export: the file
     * carries its balance, so a current or savings account is not asked for
     * one, and the currency is always asked, because the file's is not
     * necessarily the user's.
     */
    fromFile?: boolean;
    /**
     * Leave out a property's and a loan's own fields: the edit dialog shows
     * them on tabs of their own, and the account form only reports the
     * account's.
     */
    hideTypeDetails?: boolean;
    onChange: (data: AccountFormData) => void;
    errors?: Record<string, string>;
}

const initialCustomBankData: CustomBankData = {
    name: '',
    logo: null,
    logoPreview: null,
};

const initialRealEstateData: RealEstateFormData = {
    propertyType: null,
    address: '',
    purchasePrice: 0,
    purchaseDate: '',
    areaValue: '',
    areaUnit: null,
    linkedLoanAccountId: null,
    notes: '',
    revaluationPercentage: '',
};

const initialLoanData: LoanFormData = {
    annualInterestRate: '',
    loanTermMonths: '',
    startDate: '',
    originalAmount: 0,
    linkedRealEstateAccountId: null,
};

export function AccountForm({
    initialValues,
    forceAccountType,
    hiddenAccountTypes = [],
    availableLoanAccounts = [],
    usePrimaryCurrenciesOnly = false,
    isConnected = false,
    compact = false,
    fromFile = false,
    hideTypeDetails = false,
    onChange,
    errors = {},
}: AccountFormProps) {
    const { auth, currencies } = usePage<SharedData>().props;
    const currencyOptions = usePrimaryCurrenciesOnly
        ? currencies.profile
        : currencies.accounts;
    const offersUserCurrency = currencyOptions.some(
        (currency: CurrencyOption) =>
            currency.code === auth?.user?.currency_code,
    );
    const [displayName, setDisplayName] = useState(
        initialValues?.displayName ?? '',
    );
    const [selectedBankId, setSelectedBankId] = useState<string | null>(
        initialValues?.bank?.id ?? null,
    );
    const [selectedType, setSelectedType] = useState<AccountType | null>(
        initialValues?.type ??
            forceAccountType ??
            (compact ? 'checking' : null),
    );
    // The currency the reader already keeps their money in, rather than an
    // empty select on every new account. Only when the list on offer actually
    // holds it: a user whose currency is no longer offered picks one.
    const [selectedCurrency, setSelectedCurrency] =
        useState<CurrencyCode | null>(
            () =>
                initialValues?.currencyCode ??
                (offersUserCurrency
                    ? (auth.user.currency_code as CurrencyCode)
                    : null),
        );
    const [isCreatingCustomBank, setIsCreatingCustomBank] = useState(false);
    const [customBankData, setCustomBankData] = useState<CustomBankData>(
        initialCustomBankData,
    );
    const [balance, setBalance] = useState<number | null>(null);
    const [investedAmount, setInvestedAmount] = useState<number | null>(null);
    const [creditLimit, setCreditLimit] = useState<number | null>(null);
    const [realEstateData, setRealEstateData] = useState<RealEstateFormData>(
        initialValues?.realEstate ?? initialRealEstateData,
    );
    const [loanData, setLoanData] = useState<LoanFormData>(
        initialValues?.loan ?? initialLoanData,
    );
    const isRevaluationManuallySet = useRef(false);

    // Every account is worth something today, including the current account the
    // onboarding opens on. Asking only the types that move as a single number
    // sent people to a dashboard reading €0.00 one screen after being told it
    // would not be empty — a file import fills in the movements, never the
    // balance they add up to. A loan and a property keep their own wording
    // (`balanceTermCapitalized`) and their own follow-up questions. A credit
    // card is the exception: it has a limit and what is in use of it, never a
    // balance.
    const tracksCreditLimit = selectedType === 'credit_card';
    // A file import takes the balance from the file's balance column, and a
    // figure typed here first would sit on top of it as a fake drop or jump.
    const balanceComesFromFile =
        fromFile && (selectedType === 'checking' || selectedType === 'savings');
    const showBalanceField =
        selectedType !== null && !tracksCreditLimit && !balanceComesFromFile;
    // What the account is worth is only half the story on the types that grow:
    // without what went in there is no gain to read anywhere.
    const showInvestedAmountField =
        selectedType !== null && supportsInvestedAmount({ type: selectedType });
    const isRealEstate = selectedType === 'real_estate';
    const isLoan = selectedType === 'loan';
    // Asked once, when the card is opened; the card's own page edits it later.
    const showCreditLimitField = tracksCreditLimit && !initialValues;
    const availableRealEstateAccounts = availableLoanAccounts.filter(
        (account) =>
            account.type === 'real_estate' &&
            (account.linked_loan_account_id === null ||
                account.linked_loan_account_id === undefined),
    );

    // Auto-calculate revaluation % (CAGR) when purchase data and current value are provided
    useEffect(() => {
        if (!isRealEstate || isRevaluationManuallySet.current) {
            return;
        }

        const purchasePrice = realEstateData.purchasePrice;
        const purchaseDate = realEstateData.purchaseDate;
        const currentValue = balance;

        if (
            !purchasePrice ||
            purchasePrice <= 0 ||
            !purchaseDate ||
            !currentValue ||
            currentValue <= 0
        ) {
            return;
        }

        const purchaseDateObj = toLocalDate(purchaseDate);
        const today = new Date();
        const diffMs = today.getTime() - purchaseDateObj.getTime();
        const years = diffMs / (365.25 * 24 * 60 * 60 * 1000);

        if (years <= 0) {
            return;
        }

        const cagr =
            (Math.pow(currentValue / purchasePrice, 1 / years) - 1) * 100;
        const clampedCagr = Math.max(-100, Math.min(100, cagr));
        const rounded = Math.round(clampedCagr * 100) / 100;

        setRealEstateData((prev) => ({
            ...prev,
            revaluationPercentage: String(rounded),
        }));
    }, [
        isRealEstate,
        realEstateData.purchasePrice,
        realEstateData.purchaseDate,
        balance,
    ]);

    useEffect(() => {
        onChange({
            displayName,
            bankId: isCreatingCustomBank ? null : selectedBankId,
            type: selectedType,
            currencyCode: selectedCurrency,
            customBank: isCreatingCustomBank ? customBankData : null,
            balance: showBalanceField ? balance : null,
            investedAmount: showInvestedAmountField ? investedAmount : null,
            realEstate:
                isRealEstate && !hideTypeDetails ? realEstateData : null,
            loan: isLoan && !hideTypeDetails ? loanData : null,
            creditLimit: showCreditLimitField ? creditLimit : null,
        });
    }, [
        displayName,
        selectedBankId,
        selectedType,
        selectedCurrency,
        isCreatingCustomBank,
        customBankData,
        balance,
        showBalanceField,
        investedAmount,
        showInvestedAmountField,
        isRealEstate,
        isLoan,
        hideTypeDetails,
        realEstateData,
        loanData,
        showCreditLimitField,
        creditLimit,
        onChange,
    ]);

    useEffect(() => {
        if (initialValues) {
            setDisplayName(initialValues.displayName);
            setSelectedBankId(initialValues.bank?.id ?? null);
            setSelectedType(initialValues.type);
            setSelectedCurrency(initialValues.currencyCode);
            setIsCreatingCustomBank(false);
            setCustomBankData(initialCustomBankData);
            setRealEstateData(
                initialValues.realEstate ?? initialRealEstateData,
            );
            setLoanData(initialValues.loan ?? initialLoanData);
        }
    }, [initialValues]);

    const handleCreateCustomBank = useCallback((searchQuery: string) => {
        setIsCreatingCustomBank(true);
        setCustomBankData({
            name: searchQuery,
            logo: null,
            logoPreview: null,
        });
        setSelectedBankId(null);
    }, []);

    function handleRealEstateChange(patch: Partial<PropertyFieldsData>) {
        // A purchase figure brings the estimate back; a typed rate keeps it.
        if ('revaluationPercentage' in patch) {
            isRevaluationManuallySet.current = true;
        } else if ('purchasePrice' in patch || 'purchaseDate' in patch) {
            isRevaluationManuallySet.current = false;
        }

        setRealEstateData((prev) => ({ ...prev, ...patch }));
    }

    const handleCancelCustomBank = useCallback(() => {
        setIsCreatingCustomBank(false);
        setCustomBankData(initialCustomBankData);
    }, []);

    return (
        <>
            <div className="space-y-2">
                <Label htmlFor="display_name">{__('Name')}</Label>
                <Input
                    id="display_name"
                    className="mt-1"
                    name="display_name"
                    value={displayName}
                    onChange={(e) => setDisplayName(e.target.value)}
                    placeholder={__('Account name')}
                    required
                />
                <InputError message={errors.name} />
            </div>

            {!compact && (
                <div className="space-y-2">
                    <Label htmlFor="type">{__('Account Type')}</Label>
                    <div className="mt-1">
                        <Select
                            name="type"
                            value={selectedType ?? undefined}
                            disabled={!!forceAccountType}
                            onValueChange={(value) => {
                                const newType = value as AccountType;
                                setSelectedType(newType);
                                if (newType === 'real_estate') {
                                    setSelectedBankId(null);
                                    setIsCreatingCustomBank(false);
                                    setCustomBankData(initialCustomBankData);
                                }
                            }}
                            required
                        >
                            <SelectTrigger name="type">
                                <SelectValue
                                    placeholder={__('Select account type')}
                                />
                            </SelectTrigger>
                            <SelectContent>
                                {ACCOUNT_TYPES.filter(
                                    (type) =>
                                        !hiddenAccountTypes.includes(type),
                                ).map((type) => (
                                    <SelectItem key={type} value={type}>
                                        {formatAccountType(type)}
                                    </SelectItem>
                                ))}
                            </SelectContent>
                        </Select>
                    </div>
                    {(selectedType === 'investment' ||
                        selectedType === 'retirement') && (
                        <p className="pl-1 text-xs text-muted-foreground">
                            {__(
                                "This account type is for balance tracking only and\n                        doesn't support transactions.",
                            )}
                        </p>
                    )}
                    {isRealEstate && (
                        <p className="pl-1 text-xs text-muted-foreground">
                            {__(
                                'Track your property market value over time. Transactions are not supported.',
                            )}
                        </p>
                    )}
                </div>
            )}

            {!isRealEstate && !compact && (
                <div className="space-y-2">
                    <Label htmlFor="bank_id">
                        {isConnected ? __('Bank') : __('Bank (optional)')}
                    </Label>
                    <div className="mt-1">
                        {isCreatingCustomBank ? (
                            <CustomBankForm
                                defaultName={customBankData.name}
                                value={customBankData}
                                onChange={setCustomBankData}
                                onCancel={handleCancelCustomBank}
                            />
                        ) : (
                            <>
                                <input
                                    type="hidden"
                                    name="bank_id"
                                    value={selectedBankId ?? ''}
                                />

                                <BankCombobox
                                    value={selectedBankId}
                                    onValueChange={setSelectedBankId}
                                    defaultBank={
                                        initialValues?.bank ?? undefined
                                    }
                                    onCreateCustomBank={handleCreateCustomBank}
                                    disabled={isConnected}
                                />
                            </>
                        )}
                    </div>
                    <InputError message={errors.bank_id} />
                    {!isCreatingCustomBank && (
                        <p className="pl-1 text-xs text-muted-foreground">
                            {isConnected
                                ? __(
                                      'A connected account keeps the bank of its connection.',
                                  )
                                : __(
                                      'Leave empty for cash or any account without a bank.',
                                  )}
                        </p>
                    )}
                </div>
            )}

            {(!compact || !offersUserCurrency || fromFile) && (
                <div className="space-y-2">
                    <Label htmlFor="currency_code">{__('Currency')}</Label>
                    <div className="mt-1">
                        <Select
                            name="currency_code"
                            value={selectedCurrency ?? undefined}
                            disabled={isConnected}
                            onValueChange={(value) =>
                                setSelectedCurrency(value as CurrencyCode)
                            }
                            required
                        >
                            <SelectTrigger name="currency_code">
                                <SelectValue
                                    placeholder={__('Select currency')}
                                />
                            </SelectTrigger>
                            <SelectContent>
                                {currencyOptions.map(
                                    (currency: CurrencyOption) => (
                                        <SelectItem
                                            key={currency.code}
                                            value={currency.code}
                                        >
                                            {currency.code} - {currency.name}
                                        </SelectItem>
                                    ),
                                )}
                            </SelectContent>
                        </Select>
                    </div>
                    {isConnected && (
                        <p className="pl-1 text-xs text-muted-foreground">
                            {__(
                                'Your bank sets the currency of a connected account.',
                            )}
                        </p>
                    )}
                    <InputError message={errors.currency_code} />
                </div>
            )}

            {showBalanceField && selectedCurrency && !initialValues && (
                <div className="space-y-2">
                    <Label htmlFor="balance">
                        {balanceTermCapitalized(selectedType!)}
                    </Label>
                    <div className="mt-1">
                        <AmountInput
                            id="balance"
                            value={balance ?? 0}
                            onChange={setBalance}
                            currencyCode={selectedCurrency}
                        />
                    </div>
                    {/* The short form has two fields; calling one of them
                        optional invites skipping the balance, and a skipped
                        balance opens the dashboard on zero. */}
                    {!compact && (
                        <p className="pl-1 text-xs text-muted-foreground">
                            {__(
                                'Optional. Set the current balance for this account.',
                            )}
                        </p>
                    )}
                </div>
            )}

            {showCreditLimitField && selectedCurrency && (
                <div className="space-y-2">
                    <Label htmlFor="credit_limit">{__('Credit limit')}</Label>
                    <div className="mt-1">
                        <AmountInput
                            id="credit_limit"
                            value={creditLimit ?? 0}
                            onChange={(valueInCents) =>
                                setCreditLimit(
                                    valueInCents > 0 ? valueInCents : null,
                                )
                            }
                            currencyCode={selectedCurrency}
                        />
                    </div>
                    <p className="pl-1 text-xs text-muted-foreground">
                        {__(
                            'Optional. The most your bank lets you spend on this card.',
                        )}
                    </p>
                    <InputError message={errors.credit_limit} />
                </div>
            )}

            {showInvestedAmountField && selectedCurrency && !initialValues && (
                <div className="space-y-2">
                    <Label htmlFor="invested_amount">
                        {__('Invested amount')}
                    </Label>
                    <div className="mt-1">
                        <AmountInput
                            id="invested_amount"
                            value={investedAmount ?? 0}
                            onChange={setInvestedAmount}
                            currencyCode={selectedCurrency}
                        />
                    </div>
                    <p className="pl-1 text-xs text-muted-foreground">
                        {__(
                            'Total money you put into this account. Used to calculate gains/losses.',
                        )}
                    </p>
                </div>
            )}

            {isLoan && selectedCurrency && !hideTypeDetails && (
                <>
                    <LoanTermsFields
                        value={loanData}
                        onChange={(patch) =>
                            setLoanData((prev) => ({ ...prev, ...patch }))
                        }
                        currencyCode={selectedCurrency}
                        errors={{
                            annualInterestRate: errors.annual_interest_rate,
                            loanTermMonths: errors.loan_term_months,
                            startDate: errors.loan_start_date,
                            originalAmount: errors.original_amount,
                        }}
                    />

                    {availableRealEstateAccounts.length > 0 && (
                        <div className="space-y-2">
                            <Label htmlFor="linked_real_estate_account_id">
                                {__('Linked Property')}
                            </Label>
                            <p className="text-xs text-muted-foreground">
                                {__(
                                    'Optionally link this loan to an existing unlinked real-estate account.',
                                )}
                            </p>
                            <div className="mt-1">
                                <Select
                                    name="linked_real_estate_account_id"
                                    value={
                                        loanData.linkedRealEstateAccountId ??
                                        'none'
                                    }
                                    onValueChange={(value) =>
                                        setLoanData((prev) => ({
                                            ...prev,
                                            linkedRealEstateAccountId:
                                                value === 'none' ? null : value,
                                        }))
                                    }
                                >
                                    <SelectTrigger name="linked_real_estate_account_id">
                                        <SelectValue
                                            placeholder={__(
                                                'No linked property',
                                            )}
                                        />
                                    </SelectTrigger>
                                    <SelectContent>
                                        <SelectItem value="none">
                                            {__('No linked property')}
                                        </SelectItem>
                                        {availableRealEstateAccounts.map(
                                            (realEstateAccount) => (
                                                <SelectItem
                                                    key={realEstateAccount.id}
                                                    value={realEstateAccount.id}
                                                >
                                                    {realEstateAccount.name}
                                                </SelectItem>
                                            ),
                                        )}
                                    </SelectContent>
                                </Select>
                            </div>
                            <InputError
                                message={errors.linked_real_estate_account_id}
                            />
                        </div>
                    )}

                    <p className="pl-1 text-xs text-muted-foreground">
                        {__(
                            'Optional. Provide loan details to automatically project your owed amount over time.',
                        )}
                    </p>
                </>
            )}

            {isRealEstate && !hideTypeDetails && (
                <PropertyFields
                    value={realEstateData}
                    onChange={handleRealEstateChange}
                    currencyCode={selectedCurrency ?? 'USD'}
                    errors={{
                        propertyType: errors.property_type,
                        purchaseDate: errors.purchase_date,
                        purchasePrice: errors.purchase_price,
                        revaluationPercentage: errors.revaluation_percentage,
                    }}
                >
                    {availableLoanAccounts.length > 0 && (
                        <LinkedLoanSelect
                            value={realEstateData.linkedLoanAccountId}
                            onChange={(linkedLoanAccountId) =>
                                setRealEstateData((prev) => ({
                                    ...prev,
                                    linkedLoanAccountId,
                                }))
                            }
                            loanAccounts={availableLoanAccounts}
                            hint={__(
                                'Link a loan account to track equity (market value minus owed amount).',
                            )}
                        />
                    )}
                </PropertyFields>
            )}
        </>
    );
}
