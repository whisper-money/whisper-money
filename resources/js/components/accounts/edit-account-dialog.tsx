import { update as updateLoanDetail } from '@/actions/App/Http/Controllers/LoanDetailController';
import { update as updateRealEstateDetail } from '@/actions/App/Http/Controllers/RealEstateDetailController';
import { update } from '@/actions/App/Http/Controllers/Settings/AccountController';
import { store as storeBank } from '@/actions/App/Http/Controllers/Settings/BankController';
import InputError from '@/components/input-error';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import {
    Drawer,
    DrawerContent,
    DrawerDescription,
    DrawerHeader,
    DrawerTitle,
} from '@/components/ui/drawer';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
    SegmentedTabs,
    segmentedPanelProps,
    type SegmentedTab,
} from '@/components/ui/segmented-tabs';
import { Separator } from '@/components/ui/separator';
import { useIsMobile } from '@/hooks/use-mobile';
import { getCsrfToken } from '@/lib/csrf';
import { cn } from '@/lib/utils';
import type { Account, LoanDetail, RealEstateDetail } from '@/types/account';
import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import { useCallback, useMemo, useState, type ReactNode } from 'react';
import {
    LinkedLoanSelect,
    LoanTermsFields,
    PropertyFields,
    type LoanTermsData,
    type PropertyFieldsData,
} from './account-detail-fields';
import { AccountForm, AccountFormData } from './account-form';
import { DeleteAccountDialog } from './delete-account-dialog';

export type EditAccountTab = 'account' | 'property' | 'loan';

/** A loan account offered as a property's mortgage, with its terms. */
export interface LoanAccountOption extends Account {
    loan_detail?: LoanDetail | null;
}

export interface EditableAccount extends Account {
    /** A loan's own terms, or a property's mortgage's. */
    loan_detail?: LoanDetail | null;
    real_estate_detail?: RealEstateDetail | null;
    available_loan_accounts?: LoanAccountOption[];
    /** A property's mortgage, whose terms are `loan_detail`. */
    linked_loan_account?: Account | null;
}

interface EditAccountDialogProps {
    account: EditableAccount;
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** The tab it opens on; the account's own when the type has no such tab. */
    initialTab?: EditAccountTab;
    onSuccess?: () => void;
    redirectTo?: string;
    deleteRedirectTo?: string;
}

type Errors = Record<string, string>;
type VisitResult = { ok: true } | { ok: false; errors: Errors };

/** What the account form holds that the account endpoint saves. */
type AccountFields = Pick<
    AccountFormData,
    'displayName' | 'bankId' | 'customBank' | 'type' | 'currencyCode'
>;

interface Baseline {
    account: AccountFields;
    ownershipPercentage: string;
    ownershipAppliesToBalance: boolean;
    property: PropertyFieldsData;
    linkedLoanAccountId: string | null;
    /** The saved terms of the loan the loan tab edits. */
    loanTerms: LoanTermsData;
}

const TAB_ID_PREFIX = 'edit-account';

/** The server fields each tab shows an error under. */
const TAB_FIELDS: Record<EditAccountTab, string[]> = {
    account: [
        'name',
        'bank_id',
        'currency_code',
        'type',
        'ownership_percentage',
    ],
    property: [
        'property_type',
        'address',
        'purchase_price',
        'purchase_date',
        'area_value',
        'area_unit',
        'notes',
        'revaluation_percentage',
    ],
    loan: [
        'linked_loan_account_id',
        'annual_interest_rate',
        'loan_term_months',
        'start_date',
        'original_amount',
    ],
};

/**
 * The message for an error the failing tab has no field for, so a failed
 * save never ends on a tab that shows nothing wrong.
 */
function unplacedError(tab: EditAccountTab, errors: Errors): string | null {
    const unplaced = Object.entries(errors).find(
        ([field]) => !TAB_FIELDS[tab].includes(field),
    );

    if (unplaced) {
        return unplaced[1];
    }

    return Object.keys(errors).length === 0
        ? __('Something went wrong.')
        : null;
}

/**
 * The loans a property can be linked to. Its current mortgage is always
 * among them, archived or not, so the tab never shows a blank selection.
 */
function loanOptionsOf(account: EditableAccount): LoanAccountOption[] {
    const options = account.available_loan_accounts ?? [];
    const linked = account.linked_loan_account;

    if (!linked || options.some((loan) => loan.id === linked.id)) {
        return options;
    }

    return [...options, { ...linked, loan_detail: account.loan_detail }];
}

/** Which tabs a type gets; none means the plain account form. */
export function editAccountTabs(type: Account['type']): EditAccountTab[] {
    if (type === 'real_estate') {
        return ['account', 'property', 'loan'];
    }

    if (type === 'loan') {
        return ['account', 'loan'];
    }

    return [];
}

function propertyDataFrom(
    detail: RealEstateDetail | null | undefined,
): PropertyFieldsData {
    return {
        propertyType: detail?.property_type ?? null,
        address: detail?.address ?? '',
        purchasePrice: detail?.purchase_price ?? 0,
        purchaseDate: detail?.purchase_date?.slice(0, 10) ?? '',
        areaValue: detail?.area_value ?? '',
        areaUnit: detail?.area_unit ?? null,
        notes: detail?.notes ?? '',
        revaluationPercentage:
            detail?.revaluation_percentage != null
                ? String(detail.revaluation_percentage)
                : '',
    };
}

function loanTermsFrom(detail: LoanDetail | null | undefined): LoanTermsData {
    return {
        annualInterestRate: detail?.annual_interest_rate ?? '',
        loanTermMonths: detail?.loan_term_months?.toString() ?? '',
        startDate: detail?.start_date?.slice(0, 10) ?? '',
        originalAmount: detail?.original_amount ?? 0,
    };
}

function sameValues<Data extends object>(left: Data, right: Data): boolean {
    return (Object.keys(left) as (keyof Data)[]).every(
        (key) => left[key] === right[key],
    );
}

function accountFieldsOf(data: AccountFields): AccountFields {
    return {
        displayName: data.displayName,
        bankId: data.bankId,
        customBank: data.customBank,
        type: data.type,
        currencyCode: data.currencyCode,
    };
}

function baselineFrom(account: EditableAccount): Baseline {
    return {
        account: {
            displayName: account.name,
            bankId: account.bank?.id ?? null,
            customBank: null,
            type: account.type,
            currencyCode: account.currency_code,
        },
        ownershipPercentage: String(account.ownership_percentage ?? 100),
        ownershipAppliesToBalance:
            account.ownership_applies_to_balance ?? false,
        property: propertyDataFrom(account.real_estate_detail),
        linkedLoanAccountId:
            account.real_estate_detail?.linked_loan_account_id ?? null,
        loanTerms: loanTermsFrom(account.loan_detail),
    };
}

/** An Inertia visit as a promise, so the dialog's parts can go one by one. */
function patchVisit(url: string, data: Record<string, unknown>) {
    return new Promise<VisitResult>((resolve) => {
        router.patch(url, data as never, {
            preserveScroll: true,
            preserveState: true,
            onSuccess: () => resolve({ ok: true }),
            onError: (errors) => resolve({ ok: false, errors }),
            // Neither of the above: cancelled or a network failure.
            onFinish: () => resolve({ ok: false, errors: {} }),
        });
    });
}

async function createBank(
    customBank: NonNullable<AccountFormData['customBank']>,
) {
    const formData = new FormData();
    formData.append('name', customBank.name);
    if (customBank.logo) {
        formData.append('logo', customBank.logo);
    }

    const response = await fetch(storeBank.url(), {
        method: 'POST',
        body: formData,
        headers: {
            'X-XSRF-TOKEN': getCsrfToken(),
            Accept: 'application/json',
        },
    });

    if (!response.ok) {
        const errorData = await response.json();
        throw new Error(errorData.message || 'Failed to create bank');
    }

    const data = await response.json();
    return data.id as string;
}

function UnsavedMarker({ hasErrors }: { hasErrors: boolean }) {
    return (
        <span
            className={cn(
                'size-1.5 shrink-0 rounded-full',
                hasErrors ? 'bg-destructive' : 'bg-primary',
            )}
        >
            <span className="sr-only">
                {hasErrors ? __('Has errors') : __('Unsaved changes')}
            </span>
        </span>
    );
}

export function EditAccountDialog({
    account,
    open,
    onOpenChange,
    initialTab = 'account',
    onSuccess,
    redirectTo,
    deleteRedirectTo,
}: EditAccountDialogProps) {
    const isMobile = useIsMobile();
    const tabs = editAccountTabs(account.type);
    const hasTabs = tabs.length > 0;
    const isRealEstate = account.type === 'real_estate';
    const availableLoans = useMemo(() => loanOptionsOf(account), [account]);
    const openingTab = tabs.includes(initialTab) ? initialTab : 'account';

    const [baseline, setBaseline] = useState(() => baselineFrom(account));
    // What the account form starts from, fixed for the whole opening: the
    // form resets whenever its initial values change, and a part that saves
    // must not wipe what is typed in the others.
    const [seed, setSeed] = useState(baseline);
    const [tab, setTab] = useState<EditAccountTab>(openingTab);
    const [accountForm, setAccountForm] = useState<AccountFormData | null>(
        null,
    );
    const [ownershipPercentage, setOwnershipPercentage] = useState(
        baseline.ownershipPercentage,
    );
    const [ownershipAppliesToBalance, setOwnershipAppliesToBalance] = useState(
        baseline.ownershipAppliesToBalance,
    );
    const [property, setProperty] = useState(baseline.property);
    const [linkedLoanAccountId, setLinkedLoanAccountId] = useState(
        baseline.linkedLoanAccountId,
    );
    const [loanTerms, setLoanTerms] = useState(baseline.loanTerms);
    const [errors, setErrors] = useState<
        Partial<Record<EditAccountTab, Errors>>
    >({});
    const [submitError, setSubmitError] = useState<string | null>(null);
    const [isSubmitting, setIsSubmitting] = useState(false);
    const [deleteOpen, setDeleteOpen] = useState(false);

    // Every opening starts from what is saved now, on the tab it was opened
    // from. Done while rendering rather than in an effect, so the first
    // painted frame already shows it.
    const [wasOpen, setWasOpen] = useState(open);
    if (open !== wasOpen) {
        setWasOpen(open);
        if (open) {
            const fresh = baselineFrom(account);
            setBaseline(fresh);
            setSeed(fresh);
            setTab(openingTab);
            setAccountForm(null);
            setOwnershipPercentage(fresh.ownershipPercentage);
            setOwnershipAppliesToBalance(fresh.ownershipAppliesToBalance);
            setProperty(fresh.property);
            setLinkedLoanAccountId(fresh.linkedLoanAccountId);
            setLoanTerms(fresh.loanTerms);
            setErrors({});
            setSubmitError(null);
            setDeleteOpen(false);
        }
    }

    const accountFormInitialValues = useMemo(
        () => ({
            displayName: seed.account.displayName,
            bank: account.bank,
            type: seed.account.type ?? account.type,
            currencyCode: seed.account.currencyCode ?? account.currency_code,
            loan: hasTabs
                ? null
                : { ...seed.loanTerms, linkedRealEstateAccountId: null },
            realEstate: hasTabs
                ? null
                : {
                      ...seed.property,
                      linkedLoanAccountId: seed.linkedLoanAccountId,
                  },
        }),
        // The account's bank object is new on every reload; the seed only
        // moves when the dialog opens, and the bank with it.
        // eslint-disable-next-line react-hooks/exhaustive-deps
        [seed, hasTabs],
    );

    const handleAccountFormChange = useCallback((data: AccountFormData) => {
        setAccountForm(data);
    }, []);

    /** The loan the loan tab edits: the account itself, or the linked one. */
    const editedLoanId = isRealEstate ? linkedLoanAccountId : account.id;
    const editedLoan = isRealEstate
        ? availableLoans.find((loan) => loan.id === linkedLoanAccountId)
        : account;

    const savedTermsOf = useCallback(
        (loanId: string | null): LoanTermsData =>
            loanId === baseline.linkedLoanAccountId || !isRealEstate
                ? baseline.loanTerms
                : loanTermsFrom(
                      availableLoans.find((loan) => loan.id === loanId)
                          ?.loan_detail,
                  ),
        [baseline, isRealEstate, availableLoans],
    );

    function handleLinkedLoanChange(loanId: string | null) {
        setLinkedLoanAccountId(loanId);
        setLoanTerms(savedTermsOf(loanId));
    }

    // An empty field means "leave it as it is" rather than a silent reset to
    // full ownership. Anything else is sent as the number typed, so a decimal
    // or out-of-range value comes back as a validation error instead of being
    // quietly truncated.
    const shareIsBlank = ownershipPercentage.trim() === '';
    const sharePercentage = shareIsBlank
        ? Number(baseline.ownershipPercentage)
        : Number(ownershipPercentage);

    const accountIsDirty =
        (accountForm !== null &&
            !sameValues(accountFieldsOf(accountForm), baseline.account)) ||
        (!shareIsBlank &&
            ownershipPercentage !== baseline.ownershipPercentage) ||
        ownershipAppliesToBalance !== baseline.ownershipAppliesToBalance;
    const propertyIsDirty = !sameValues(property, baseline.property);
    const linkIsDirty =
        isRealEstate && linkedLoanAccountId !== baseline.linkedLoanAccountId;
    const loanTermsAreDirty =
        editedLoanId !== null &&
        !sameValues(loanTerms, savedTermsOf(editedLoanId));

    const dirtyTabs: Record<EditAccountTab, boolean> = {
        account: accountIsDirty,
        property: isRealEstate && propertyIsDirty,
        loan: linkIsDirty || loanTermsAreDirty,
    };
    const dirtyTabCount = tabs.filter((name) => dirtyTabs[name]).length;

    function saveAccount(): Promise<VisitResult> | VisitResult {
        const form = accountForm;
        if (!form?.type || !form.currencyCode) {
            return {
                ok: false,
                errors: { currency_code: __('This field is required.') },
            };
        }

        const submit = async (): Promise<VisitResult> => {
            let bankId: string | null = null;
            if (form.type !== 'real_estate') {
                if (form.customBank) {
                    if (!form.customBank.name.trim()) {
                        return {
                            ok: false,
                            errors: {
                                bank_id: __('Please enter a bank name.'),
                            },
                        };
                    }
                    bankId = await createBank(form.customBank);
                } else if (form.bankId) {
                    bankId = String(form.bankId);
                }
            }

            return patchVisit(update.url(account.id), {
                name: form.displayName,
                bank_id: bankId,
                type: form.type,
                currency_code: form.currencyCode,
                ownership_percentage: sharePercentage,
                ownership_applies_to_balance:
                    sharePercentage < 100 && ownershipAppliesToBalance,
                // A property is always sent with its type, which the account
                // endpoint requires of one; its other fields stay as they are.
                ...(hasTabs && isRealEstate
                    ? { property_type: baseline.property.propertyType }
                    : {}),
                ...(form.loan ? loanAccountPayload(form.loan) : {}),
                ...(form.realEstate
                    ? {
                          ...propertyPayload(form.realEstate),
                          linked_loan_account_id:
                              form.realEstate.linkedLoanAccountId || null,
                      }
                    : {}),
            });
        };

        return submit();
    }

    function buildSteps() {
        const steps: {
            tab: EditAccountTab;
            run: () => Promise<VisitResult> | VisitResult;
            saved: (current: Baseline) => Baseline;
        }[] = [];

        if (dirtyTabs.account) {
            steps.push({
                tab: 'account',
                run: saveAccount,
                // The form as it was sent, custom bank included, so a retry
                // does not create that bank a second time.
                saved: (current) => ({
                    ...current,
                    account: accountForm
                        ? accountFieldsOf(accountForm)
                        : current.account,
                    ownershipPercentage: String(sharePercentage),
                    ownershipAppliesToBalance:
                        sharePercentage < 100 && ownershipAppliesToBalance,
                }),
            });
        }

        if (dirtyTabs.property) {
            steps.push({
                tab: 'property',
                run: () =>
                    patchVisit(
                        updateRealEstateDetail.url(account.id),
                        propertyPayload(property),
                    ),
                saved: (current) => ({ ...current, property }),
            });
        }

        if (linkIsDirty) {
            steps.push({
                tab: 'loan',
                run: () =>
                    patchVisit(updateRealEstateDetail.url(account.id), {
                        linked_loan_account_id: linkedLoanAccountId,
                    }),
                saved: (current) => ({
                    ...current,
                    linkedLoanAccountId,
                    loanTerms: savedTermsOf(linkedLoanAccountId),
                }),
            });
        }

        if (loanTermsAreDirty && editedLoanId) {
            steps.push({
                tab: 'loan',
                run: () =>
                    patchVisit(updateLoanDetail.url(editedLoanId), {
                        annual_interest_rate: loanTerms.annualInterestRate,
                        loan_term_months: loanTerms.loanTermMonths,
                        start_date: loanTerms.startDate,
                        original_amount: loanTerms.originalAmount,
                    }),
                saved: (current) => ({ ...current, loanTerms }),
            });
        }

        return steps;
    }

    async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
        event.preventDefault();

        const steps = buildSteps();
        if (steps.length === 0) {
            onOpenChange(false);
            return;
        }

        setIsSubmitting(true);
        setErrors({});
        setSubmitError(null);

        try {
            for (const step of steps) {
                const result = await step.run();

                if (!result.ok) {
                    setErrors({ [step.tab]: result.errors });
                    setTab(step.tab);
                    setSubmitError(unplacedError(step.tab, result.errors));
                    return;
                }

                // A part that landed is no longer a change, so a retry after
                // a later part fails only sends what is still pending.
                setBaseline(step.saved);
            }

            onOpenChange(false);
            if (redirectTo) {
                router.visit(redirectTo);
            } else {
                onSuccess?.();
            }
        } catch (error) {
            setSubmitError(
                error instanceof Error
                    ? error.message
                    : __('Something went wrong.'),
            );
        } finally {
            setIsSubmitting(false);
        }
    }

    const propertyErrors = errors.property ?? {};
    const loanErrors = errors.loan ?? {};
    const segmentedTabs: SegmentedTab<EditAccountTab>[] = tabs.map((name) => ({
        value: name,
        label:
            name === 'account'
                ? __('Account')
                : name === 'property'
                  ? __('Property')
                  : isRealEstate
                    ? __('Mortgage')
                    : __('Loan'),
        marker:
            dirtyTabs[name] || errors[name] ? (
                <UnsavedMarker hasErrors={!!errors[name]} />
            ) : undefined,
    }));

    const accountPanel = (
        <div className="space-y-4">
            <AccountForm
                initialValues={accountFormInitialValues}
                forceAccountType={hasTabs ? account.type : undefined}
                hideTypeDetails={hasTabs}
                isConnected={!!account.banking_connection_id}
                onChange={handleAccountFormChange}
                errors={errors.account}
            />

            <div className="grid gap-2">
                <Label htmlFor="ownership-percentage">
                    {__('My share of this account (%)')}
                </Label>
                <Input
                    id="ownership-percentage"
                    type="number"
                    min={1}
                    max={100}
                    step={1}
                    value={ownershipPercentage}
                    aria-describedby="ownership-percentage-hint"
                    onChange={(event) =>
                        setOwnershipPercentage(event.target.value)
                    }
                    disabled={isSubmitting}
                />
                <p
                    id="ownership-percentage-hint"
                    className="text-xs text-muted-foreground"
                >
                    {__(
                        'For accounts you share with someone else. Income and expenses only count towards your figures by this percentage. Changing it also rewrites what this account has already spent in your budgets, past periods included.',
                    )}
                </p>
                <InputError message={errors.account?.ownership_percentage} />

                {sharePercentage < 100 && (
                    <div className="flex items-start gap-2 pt-1">
                        <Checkbox
                            id="ownership-applies-to-balance"
                            checked={ownershipAppliesToBalance}
                            onCheckedChange={(checked) =>
                                setOwnershipAppliesToBalance(checked === true)
                            }
                            disabled={isSubmitting}
                        />
                        <Label
                            htmlFor="ownership-applies-to-balance"
                            className="cursor-pointer font-normal"
                        >
                            {__(
                                'Apply it to the balance too, so only my share counts towards net worth',
                            )}
                        </Label>
                    </div>
                )}
            </div>
        </div>
    );

    const propertyPanel = (
        <div className="space-y-4">
            <PropertyFields
                value={property}
                onChange={(patch) =>
                    setProperty((previous) => ({ ...previous, ...patch }))
                }
                currencyCode={account.currency_code}
                columns={2}
                idPrefix="edit_"
                errors={{
                    propertyType: propertyErrors.property_type,
                    address: propertyErrors.address,
                    purchasePrice: propertyErrors.purchase_price,
                    purchaseDate: propertyErrors.purchase_date,
                    areaValue: propertyErrors.area_value,
                    areaUnit: propertyErrors.area_unit,
                    notes: propertyErrors.notes,
                    revaluationPercentage:
                        propertyErrors.revaluation_percentage,
                }}
            />
        </div>
    );

    const loanTermsFields = editedLoan && (
        <LoanTermsFields
            value={loanTerms}
            onChange={(patch) =>
                setLoanTerms((previous) => ({ ...previous, ...patch }))
            }
            currencyCode={editedLoan.currency_code ?? account.currency_code}
            columns={2}
            idPrefix="edit_"
            errors={{
                annualInterestRate: loanErrors.annual_interest_rate,
                loanTermMonths: loanErrors.loan_term_months,
                startDate: loanErrors.start_date,
                originalAmount: loanErrors.original_amount,
            }}
        />
    );

    const loanPanel = isRealEstate ? (
        <div className="space-y-4">
            <LinkedLoanSelect
                value={linkedLoanAccountId}
                onChange={handleLinkedLoanChange}
                loanAccounts={availableLoans}
                idPrefix="edit_"
                error={loanErrors.linked_loan_account_id}
                hint={
                    linkedLoanAccountId
                        ? undefined
                        : availableLoans.length > 0
                          ? __(
                                'Pick the loan that pays for this property to see and edit its terms here.',
                            )
                          : __(
                                'You have no loan accounts yet. Create one to link it here.',
                            )
                }
            />
            {editedLoan && (
                <>
                    <Separator />
                    {loanTermsFields}
                    <p className="pl-1 text-xs text-muted-foreground">
                        {__('Saved on the “:name” account.', {
                            name: editedLoan.name,
                        })}
                    </p>
                </>
            )}
        </div>
    ) : (
        <div className="space-y-4">
            {loanTermsFields}
            <p className="pl-1 text-xs text-muted-foreground">
                {__(
                    'Optional. Provide loan details to automatically project your owed amount over time.',
                )}
            </p>
        </div>
    );

    const panels: Record<EditAccountTab, ReactNode> = {
        account: accountPanel,
        property: propertyPanel,
        loan: loanPanel,
    };

    const dirtySummary =
        dirtyTabCount === 0
            ? __('No changes')
            : dirtyTabCount === 1
              ? __('Changes in 1 tab')
              : __('Changes in :count tabs', { count: dirtyTabCount });

    const title = hasTabs
        ? __('Edit :name', { name: account.name })
        : __('Edit Account');
    const description = isRealEstate
        ? __('The account, the property and its mortgage, in one place.')
        : hasTabs
          ? __('The account and its loan terms, in one place.')
          : __('Update the account information.');

    const showDelete = !!deleteRedirectTo && tab === 'account';

    const footer = (
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:items-center sm:justify-between">
            {showDelete ? (
                <Button
                    type="button"
                    variant="ghost"
                    className="text-destructive hover:bg-destructive/10 hover:text-destructive dark:hover:bg-destructive/20"
                    onClick={() => setDeleteOpen(true)}
                    disabled={isSubmitting}
                >
                    {__('Delete account')}
                </Button>
            ) : hasTabs ? (
                <span
                    className="text-center text-xs text-muted-foreground sm:text-left"
                    aria-live="polite"
                >
                    {dirtySummary}
                </span>
            ) : (
                <span />
            )}

            <div className="grid grid-cols-2 gap-2 sm:flex sm:justify-end">
                <Button
                    type="button"
                    variant="outline"
                    onClick={() => onOpenChange(false)}
                    disabled={isSubmitting}
                >
                    {__('Cancel')}
                </Button>
                <Button type="submit" disabled={isSubmitting}>
                    {isSubmitting ? __('Saving...') : __('Save')}
                </Button>
            </div>
        </div>
    );

    const body = (
        <form
            onSubmit={handleSubmit}
            className="flex min-h-0 flex-1 flex-col gap-4"
            noValidate={hasTabs}
        >
            {hasTabs && (
                <SegmentedTabs
                    idPrefix={TAB_ID_PREFIX}
                    tabs={segmentedTabs}
                    value={tab}
                    onValueChange={setTab}
                    aria-label={title}
                />
            )}

            <div
                className={cn(
                    'min-h-0 flex-1 overflow-y-auto outline-none max-md:-mx-4 max-md:px-4',
                    hasTabs && 'sm:min-h-[26rem]',
                )}
            >
                {/* Every panel stays mounted, so a draft survives a visit to
                    another tab. */}
                {(hasTabs ? tabs : (['account'] as const)).map((name) => (
                    <div
                        key={name}
                        hidden={name !== tab}
                        className="outline-none"
                        {...(hasTabs
                            ? segmentedPanelProps(TAB_ID_PREFIX, name)
                            : {})}
                    >
                        {panels[name]}
                    </div>
                ))}
            </div>

            {submitError && <InputError message={submitError} />}

            {footer}
        </form>
    );

    // Outside the form: its own form submits through a portal, and React
    // bubbles that submit up the component tree into this one.
    const deleteDialog = deleteRedirectTo && (
        <DeleteAccountDialog
            account={account}
            open={deleteOpen}
            onOpenChange={setDeleteOpen}
            redirectTo={deleteRedirectTo}
        />
    );

    if (isMobile) {
        return (
            <Drawer open={open} onOpenChange={onOpenChange}>
                <DrawerContent className="max-h-[92dvh] data-[vaul-drawer-direction=bottom]:max-h-[92dvh]">
                    <DrawerHeader className="text-left group-data-[vaul-drawer-direction=bottom]/drawer-content:text-left">
                        <DrawerTitle>{title}</DrawerTitle>
                        <DrawerDescription>{description}</DrawerDescription>
                    </DrawerHeader>
                    <div className="flex min-h-0 flex-1 flex-col px-4 pb-4">
                        {body}
                    </div>
                    {deleteDialog}
                </DrawerContent>
            </Drawer>
        );
    }

    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent
                hasKeyboard
                className={cn(
                    'flex flex-col',
                    hasTabs ? 'sm:max-w-[560px]' : 'sm:max-w-[425px]',
                )}
            >
                <DialogHeader>
                    <DialogTitle>{title}</DialogTitle>
                    <DialogDescription>{description}</DialogDescription>
                </DialogHeader>
                {body}
                {deleteDialog}
            </DialogContent>
        </Dialog>
    );
}

function propertyPayload(data: PropertyFieldsData) {
    return {
        property_type: data.propertyType,
        address: data.address || null,
        purchase_price: data.purchasePrice || null,
        purchase_date: data.purchaseDate || null,
        area_value: data.areaValue || null,
        area_unit: data.areaUnit,
        notes: data.notes || null,
        revaluation_percentage: data.revaluationPercentage || null,
    };
}

/** A loan's terms as the account endpoint names them, on a type change. */
function loanAccountPayload(data: LoanTermsData) {
    return {
        annual_interest_rate: data.annualInterestRate || null,
        loan_term_months: data.loanTermMonths || null,
        loan_start_date: data.startDate || null,
        original_amount: data.originalAmount ?? null,
    };
}
