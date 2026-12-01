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
import { Textarea } from '@/components/ui/textarea';
import { cn } from '@/lib/utils';
import {
    AREA_UNITS,
    PROPERTY_TYPES,
    formatAreaUnit,
    formatPropertyType,
    type Account,
    type AreaUnit,
    type CurrencyCode,
    type PropertyType,
} from '@/types/account';
import { __ } from '@/utils/i18n';
import type { ReactNode } from 'react';

/** What a property is, as the create form and the edit dialog type it. */
export interface PropertyFieldsData {
    propertyType: PropertyType | null;
    address: string;
    purchasePrice: number;
    purchaseDate: string;
    areaValue: string;
    areaUnit: AreaUnit | null;
    notes: string;
    revaluationPercentage: string;
}

/** The terms of a loan, without what it is linked to. */
export interface LoanTermsData {
    annualInterestRate: string;
    loanTermMonths: string;
    startDate: string;
    originalAmount: number;
}

type FieldErrors<Data> = Partial<Record<keyof Data, string>>;

/**
 * Two columns where there is room for them (the edit dialog), one where there
 * is not (the narrow create dialog).
 */
function FieldGrid({
    columns,
    children,
}: {
    columns: 1 | 2;
    children: ReactNode;
}) {
    return (
        <div
            className={cn(
                'grid gap-4',
                columns === 2 && 'sm:grid-cols-2 [&>*]:min-w-0',
            )}
        >
            {children}
        </div>
    );
}

interface PropertyFieldsProps {
    value: PropertyFieldsData;
    onChange: (patch: Partial<PropertyFieldsData>) => void;
    currencyCode: CurrencyCode;
    errors?: FieldErrors<PropertyFieldsData>;
    columns?: 1 | 2;
    /** Prefixes the input ids, so the fields can sit next to other forms. */
    idPrefix?: string;
    /** Rendered between the area and the notes (the create form's loan link). */
    children?: ReactNode;
}

export function PropertyFields({
    value,
    onChange,
    currencyCode,
    errors = {},
    columns = 1,
    idPrefix = '',
    children,
}: PropertyFieldsProps) {
    const id = (name: string) => `${idPrefix}${name}`;

    return (
        <>
            <FieldGrid columns={columns}>
                <div className="space-y-2">
                    <Label htmlFor={id('property_type')}>
                        {__('Property Type')}
                    </Label>
                    <Select
                        name="property_type"
                        value={value.propertyType ?? undefined}
                        onValueChange={(propertyType) =>
                            onChange({
                                propertyType: propertyType as PropertyType,
                            })
                        }
                        required
                    >
                        <SelectTrigger
                            id={id('property_type')}
                            name="property_type"
                        >
                            <SelectValue
                                placeholder={__('Select property type')}
                            />
                        </SelectTrigger>
                        <SelectContent>
                            {PROPERTY_TYPES.map((type) => (
                                <SelectItem key={type} value={type}>
                                    {formatPropertyType(type)}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                    <InputError message={errors.propertyType} />
                </div>

                <div className="space-y-2">
                    <Label htmlFor={id('purchase_date')}>
                        {__('Purchase Date')}
                    </Label>
                    <Input
                        id={id('purchase_date')}
                        type="date"
                        value={value.purchaseDate}
                        onChange={(event) =>
                            onChange({ purchaseDate: event.target.value })
                        }
                    />
                    <InputError message={errors.purchaseDate} />
                </div>
            </FieldGrid>

            <div className="space-y-2">
                <Label htmlFor={id('address')}>{__('Address')}</Label>
                <Input
                    id={id('address')}
                    name="address"
                    value={value.address}
                    onChange={(event) =>
                        onChange({ address: event.target.value })
                    }
                    placeholder={__('Property address')}
                />
                <InputError message={errors.address} />
            </div>

            <FieldGrid columns={columns}>
                <div className="space-y-2">
                    <Label htmlFor={id('purchase_price')}>
                        {__('Purchase Price')}
                    </Label>
                    <AmountInput
                        id={id('purchase_price')}
                        value={value.purchasePrice}
                        onChange={(purchasePrice) =>
                            onChange({ purchasePrice })
                        }
                        currencyCode={currencyCode}
                    />
                    <InputError message={errors.purchasePrice} />
                </div>

                <div className="space-y-2">
                    <Label htmlFor={id('revaluation_percentage')}>
                        {__('Annual Revaluation (%)')}
                    </Label>
                    <Input
                        id={id('revaluation_percentage')}
                        type="number"
                        value={value.revaluationPercentage}
                        onChange={(event) =>
                            onChange({
                                revaluationPercentage: event.target.value,
                            })
                        }
                        placeholder="0.00"
                        min="-100"
                        max="100"
                        step="0.01"
                        aria-describedby={id('revaluation_percentage_hint')}
                    />
                    <InputError message={errors.revaluationPercentage} />
                </div>
            </FieldGrid>
            <p
                id={id('revaluation_percentage_hint')}
                className="-mt-2 pl-1 text-xs text-muted-foreground"
            >
                {__(
                    'Annual percentage applied monthly. Use negative values for depreciation.',
                )}
            </p>

            <div className="grid grid-cols-2 gap-4 [&>*]:min-w-0">
                <div className="space-y-2">
                    <Label htmlFor={id('area_value')}>{__('Area')}</Label>
                    <Input
                        id={id('area_value')}
                        type="number"
                        value={value.areaValue}
                        onChange={(event) =>
                            onChange({ areaValue: event.target.value })
                        }
                        placeholder="0"
                        min="0"
                        step="0.01"
                    />
                    <InputError message={errors.areaValue} />
                </div>
                <div className="space-y-2">
                    <Label htmlFor={id('area_unit')}>{__('Unit')}</Label>
                    <Select
                        name="area_unit"
                        value={value.areaUnit ?? undefined}
                        onValueChange={(areaUnit) =>
                            onChange({ areaUnit: areaUnit as AreaUnit })
                        }
                    >
                        <SelectTrigger id={id('area_unit')} name="area_unit">
                            <SelectValue placeholder={__('Select unit')} />
                        </SelectTrigger>
                        <SelectContent>
                            {AREA_UNITS.map((unit) => (
                                <SelectItem key={unit} value={unit}>
                                    {formatAreaUnit(unit)}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                    <InputError message={errors.areaUnit} />
                </div>
            </div>

            {children}

            <div className="space-y-2">
                <Label htmlFor={id('notes')}>{__('Notes')}</Label>
                <Textarea
                    id={id('notes')}
                    name="notes"
                    value={value.notes}
                    onChange={(event) =>
                        onChange({ notes: event.target.value })
                    }
                    placeholder={__('Additional notes about this property')}
                    rows={3}
                />
                <InputError message={errors.notes} />
            </div>
        </>
    );
}

interface LoanTermsFieldsProps {
    value: LoanTermsData;
    onChange: (patch: Partial<LoanTermsData>) => void;
    currencyCode: CurrencyCode;
    errors?: FieldErrors<LoanTermsData>;
    columns?: 1 | 2;
    idPrefix?: string;
}

export function LoanTermsFields({
    value,
    onChange,
    currencyCode,
    errors = {},
    columns = 1,
    idPrefix = '',
}: LoanTermsFieldsProps) {
    const id = (name: string) => `${idPrefix}${name}`;

    return (
        <FieldGrid columns={columns}>
            <div className="space-y-2">
                <Label htmlFor={id('annual_interest_rate')}>
                    {__('Annual Interest Rate (%)')}
                </Label>
                <Input
                    id={id('annual_interest_rate')}
                    type="number"
                    value={value.annualInterestRate}
                    onChange={(event) =>
                        onChange({ annualInterestRate: event.target.value })
                    }
                    placeholder="3.5"
                    min="0"
                    max="100"
                    step="0.001"
                />
                <InputError message={errors.annualInterestRate} />
            </div>

            <div className="space-y-2">
                <Label htmlFor={id('loan_term_months')}>
                    {__('Loan Term (months)')}
                </Label>
                <Input
                    id={id('loan_term_months')}
                    type="number"
                    value={value.loanTermMonths}
                    onChange={(event) =>
                        onChange({ loanTermMonths: event.target.value })
                    }
                    placeholder="360"
                    min="1"
                    max="600"
                    aria-describedby={id('loan_term_months_hint')}
                />
                <InputError message={errors.loanTermMonths} />
                <p
                    id={id('loan_term_months_hint')}
                    className="pl-1 text-xs text-muted-foreground"
                >
                    {__('e.g. 360 for a 30-year mortgage')}
                </p>
            </div>

            <div className="space-y-2">
                <Label htmlFor={id('loan_start_date')}>
                    {__('Loan Start Date')}
                </Label>
                <Input
                    id={id('loan_start_date')}
                    type="date"
                    value={value.startDate}
                    onChange={(event) =>
                        onChange({ startDate: event.target.value })
                    }
                />
                <InputError message={errors.startDate} />
            </div>

            <div className="space-y-2">
                <Label htmlFor={id('original_amount')}>
                    {__('Original Loan Amount')}
                </Label>
                <AmountInput
                    id={id('original_amount')}
                    value={value.originalAmount}
                    onChange={(originalAmount) => onChange({ originalAmount })}
                    currencyCode={currencyCode}
                />
                <InputError message={errors.originalAmount} />
            </div>
        </FieldGrid>
    );
}

const NO_LINKED_LOAN = 'none';

interface LinkedLoanSelectProps {
    value: string | null;
    onChange: (loanAccountId: string | null) => void;
    loanAccounts: Account[];
    hint?: ReactNode;
    error?: string;
    idPrefix?: string;
}

/** Which loan account pays for a property: what its equity is read against. */
export function LinkedLoanSelect({
    value,
    onChange,
    loanAccounts,
    hint,
    error,
    idPrefix = '',
}: LinkedLoanSelectProps) {
    const id = `${idPrefix}linked_loan_account_id`;

    return (
        <div className="space-y-2">
            <Label htmlFor={id}>{__('Linked Mortgage / Loan')}</Label>
            <Select
                name="linked_loan_account_id"
                value={value ?? NO_LINKED_LOAN}
                onValueChange={(selected) =>
                    onChange(selected === NO_LINKED_LOAN ? null : selected)
                }
            >
                <SelectTrigger
                    id={id}
                    name="linked_loan_account_id"
                    aria-describedby={hint ? `${id}_hint` : undefined}
                >
                    <SelectValue placeholder={__('No linked loan')} />
                </SelectTrigger>
                <SelectContent>
                    <SelectItem value={NO_LINKED_LOAN}>
                        {__('No linked loan')}
                    </SelectItem>
                    {loanAccounts.map((loan) => (
                        <SelectItem key={loan.id} value={loan.id}>
                            {loan.name}
                            {loan.bank ? ` (${loan.bank.name})` : ''}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
            {hint && (
                <p
                    id={`${id}_hint`}
                    className="pl-1 text-xs text-muted-foreground"
                >
                    {hint}
                </p>
            )}
            <InputError message={error} />
        </div>
    );
}
