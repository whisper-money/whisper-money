import { destroy } from '@/actions/App/Http/Controllers/Settings/AutomationRuleController';
import { CategoryIcon } from '@/components/shared/category-combobox';
import { LabelCombobox } from '@/components/shared/label-combobox';
import { Shortcut } from '@/components/shortcuts/shortcut';
import { ShortcutKbd } from '@/components/shortcuts/shortcut-kbd';
import { CategorySelect } from '@/components/transactions/category-select';
import { DiscardChangesDialog } from '@/components/transactions/discard-changes-dialog';
import { TransactionRowDropdownMenuContent } from '@/components/transactions/transaction-row-dropdown-menu';
import {
    TransactionSharePanel,
    TransactionShareRow,
} from '@/components/transactions/transaction-share-panel';
import { AmountDisplay } from '@/components/ui/amount-display';
import { AmountInput } from '@/components/ui/amount-input';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Checkbox } from '@/components/ui/checkbox';
import {
    Collapsible,
    CollapsibleContent,
    CollapsibleTrigger,
} from '@/components/ui/collapsible';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
} from '@/components/ui/dialog';
import {
    DropdownMenu,
    DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Label as FormLabel } from '@/components/ui/label';
import {
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@/components/ui/select';
import { Textarea } from '@/components/ui/textarea';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { ownsBalanceUpdates } from '@/hooks/use-owns-balance-updates';
import { useShortcutHint } from '@/hooks/use-shortcut';
import { useTransactionShareDraft } from '@/hooks/use-transaction-share-draft';
import { fetchJson } from '@/lib/fetch-json';
import { recordManualCategorization } from '@/lib/manual-categorization';
import { captureEvent } from '@/lib/posthog';
import { refreshPageAfterWrite } from '@/lib/refresh-page';
import { evaluateRulesForNewTransaction } from '@/lib/rule-engine';
import { readStoredValue, writeStoredValue } from '@/lib/safe-storage';
import {
    getTransactionRowActions,
    type TransactionRowActionHandlers,
} from '@/lib/transaction-row-actions';
import { canSplit } from '@/lib/transaction-splits';
import { appendNoteIfNotPresent, cn } from '@/lib/utils';
import { transactionSyncService } from '@/services/transaction-sync';
import { type SharedData } from '@/types';
import {
    filterTransactionalAccounts,
    type Account,
    type Bank,
    type CurrencyCode,
    type CurrencyOption,
} from '@/types/account';
import { type AutomationRule } from '@/types/automation-rule';
import { type Category } from '@/types/category';
import { isArchivedLabel, type Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';
import { toMajorUnits, toMinorUnits } from '@/utils/currency';
import { formatDate, todayDateString } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import { getYear, isValid, parseISO } from 'date-fns';
import {
    CalendarDays,
    ChevronDown,
    ChevronRight,
    ChevronUp,
    CircleDollarSign,
    CircleSlash,
    CreditCard,
    FileText,
    HelpCircle,
    Landmark,
    Lock,
    MoreHorizontal,
    Split,
} from 'lucide-react';
import {
    useEffect,
    useEffectEvent,
    useRef,
    useState,
    type ReactNode,
} from 'react';
import { toast } from 'sonner';

export type TransactionCreateOrigin =
    | 'quick_add'
    | 'full_dialog'
    | 'account_page'
    | 'header'
    | 'duplicate'
    | 'widget';

interface EditTransactionDialogProps {
    transaction: ServerTransaction | null;
    categories: Category[];
    accounts: Account[];
    banks: Bank[];
    labels: Label[];
    automationRules?: AutomationRule[];
    open: boolean;
    onOpenChange: (open: boolean) => void;
    onSuccess: (transaction: ServerTransaction) => void;
    onCategorized?: (
        transaction: ServerTransaction,
        category: Category,
        source: 'edit_transaction_modal',
    ) => void;
    onLabelCreated?: (label: Label) => void;
    onSplit?: (transaction: ServerTransaction) => void;
    /**
     * Edit mode: the row menu's actions (delete among them), offered in the
     * header's More actions menu.
     */
    rowActions?: TransactionRowActionHandlers;
    mode: 'create' | 'edit';
    initialAccountId?: string | null;
    /**
     * Create mode only: open the form filled in from this transaction, dated
     * today, for the recurring ones entered by hand.
     */
    duplicateFrom?: ServerTransaction | null;
    /** Which surface opened the dialog, for `transaction_created`. */
    origin?: TransactionCreateOrigin;
    /**
     * Reopen the dialog on a transaction that was just created, for the
     * "Change category" way out of a rule that categorized it unseen. Without
     * it the toast offers only the undo.
     */
    onRequestEdit?: (transaction: ServerTransaction) => void;
}

const STORAGE_KEY_UPDATE_BALANCE =
    'whisper_money_update_balance_on_transaction';
const STORAGE_KEY_LAST_ACCOUNT = 'whisper_money_last_transaction_account';

/**
 * The chips that stand in for the account, date and balance fields while the
 * create form is collapsed. Pill-shaped, and sized so the row reads as one
 * strip of defaults rather than three controls.
 */
const CHIP_CLASS =
    'flex h-[30px] w-fit items-center gap-1.5 rounded-full border border-input bg-muted px-2.5 text-xs font-medium text-muted-foreground shadow-none hover:bg-accent hover:text-accent-foreground';

/** A bordered group of `SettingsRow`s, one hairline between each. */
function SettingsGroup({ children }: { children: ReactNode }) {
    return (
        <Card size="flush">
            <div className="divide-y overflow-hidden rounded-[inherit]">
                {children}
            </div>
        </Card>
    );
}

// Everything that decides where the title's text wraps and how tall it is, shared
// by the textarea and the hidden copy that sizes it.
const TITLE_TEXT_CLASS =
    'px-2 py-1 text-lg leading-snug font-semibold break-words md:text-lg';

/** A small text action sitting under a field: More options, Split, the details. */
const INLINE_ACTION_CLASS = '-ml-2 w-fit px-2 text-muted-foreground';

/**
 * One line of a settings-style group: its name on the left, the control or
 * value on the right. With `htmlFor` the name labels that control.
 */
function SettingsRow({
    label,
    htmlFor,
    children,
}: {
    label: string;
    htmlFor?: string;
    children: ReactNode;
}) {
    return (
        <div className="flex min-h-12 items-center justify-between gap-4 px-3 py-2 text-sm">
            {htmlFor ? (
                <FormLabel
                    htmlFor={htmlFor}
                    className="shrink-0 font-normal text-muted-foreground"
                >
                    {label}
                </FormLabel>
            ) : (
                <span className="shrink-0 text-muted-foreground">{label}</span>
            )}
            {children}
        </div>
    );
}

/**
 * A transaction date as the dialog shows it in plain text: the year is dropped
 * when it is the current one, and the month name is capitalized for the locales
 * that lowercase it. A value parseISO cannot read is shown as it was typed.
 */
function formatTransactionDate(date: string, locale: string): string {
    const parsed = parseISO(date);

    if (!isValid(parsed)) {
        return date;
    }

    const formatString =
        getYear(parsed) === getYear(new Date()) ? 'MMMM d' : 'MMMM d, yyyy';
    const formatted = formatDate(parsed, formatString, locale);

    return formatted.charAt(0).toUpperCase() + formatted.slice(1);
}

/**
 * An amount converted to the account's currency at the transaction's own date,
 * the same date every total in the app converts at.
 *
 * Null whenever there is nothing to show: the two currencies match, the amount
 * is still empty, the request failed (offline), or the server has no rate for
 * that day. A figure that could not be converted is never rendered as one.
 */
function useConvertedAmount(
    amountInMinorUnits: number,
    from: CurrencyCode,
    to: CurrencyCode | undefined,
    date: string,
): number | null {
    const [converted, setConverted] = useState<number | null>(null);

    useEffect(() => {
        setConverted(null);

        if (!to || from === to || amountInMinorUnits === 0 || !date) {
            return;
        }

        let cancelled = false;
        const params = new URLSearchParams({
            from,
            to,
            date,
            amount: String(amountInMinorUnits),
        });

        // The amount changes with every keystroke: ask once it settles.
        const timer = setTimeout(() => {
            fetchJson<{ amount: number | null }>(`/api/exchange-rate?${params}`)
                .then((json) => {
                    if (!cancelled) {
                        setConverted(json.amount);
                    }
                })
                .catch(() => {
                    // Offline or a rate we could not reach: the original alone.
                });
        }, 300);

        return () => {
            cancelled = true;
            clearTimeout(timer);
        };
    }, [amountInMinorUnits, from, to, date]);

    return converted;
}

function labelIdsOf(source: ServerTransaction): string[] {
    return source.label_ids || source.labels?.map((l) => l.id) || [];
}

export function EditTransactionDialog({
    transaction,
    categories,
    accounts,
    banks,
    labels,
    automationRules = [],
    open,
    onOpenChange,
    onSuccess,
    onCategorized,
    onLabelCreated,
    onSplit,
    rowActions,
    mode,
    initialAccountId = null,
    duplicateFrom = null,
    origin = 'full_dialog',
    onRequestEdit,
}: EditTransactionDialogProps) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const { auth, currencies } = usePage<SharedData>().props;
    const userCurrencyCode = auth.user.currency_code;

    const [transactionDate, setTransactionDate] = useState('');
    const [description, setDescription] = useState('');
    const [unsignedAmount, setUnsignedAmount] = useState<number>(0);
    const [transactionType, setTransactionType] = useState<
        'expense' | 'income'
    >('expense');
    // Collapsed on every open, never remembered: how often the reader reaches
    // for "More options" is the measurement, and a sticky expansion would
    // answer it for them. `transaction_created.expanded` carries the answer.
    const [expanded, setExpanded] = useState(false);
    const [showDateField, setShowDateField] = useState(false);
    // What the chips were filled with when the dialog opened, so a correction
    // is told apart from a default that was already right. They deliberately
    // survive "Save and add another": a default that was wrong for the first
    // entry of a batch was wrong for the rest of it too.
    const defaultAccountId = useRef('');
    const defaultDate = useRef('');
    const defaultCategoryId = useRef('null');
    // Only the first save is the copy: what "Save and add another" brings next
    // is a transaction of its own, so rules and analytics treat it as one.
    const isDuplicate = useRef(false);
    const amountInputRef = useRef<HTMLInputElement>(null);
    const formRef = useRef<HTMLFormElement>(null);
    const notesRef = useRef<HTMLTextAreaElement>(null);
    const sourceDetailsRef = useRef<HTMLDivElement>(null);
    const saveShortcut = useShortcutHint('transaction-dialog.save');
    const addNoteShortcut = useShortcutHint('transaction-dialog.add-note');
    const [focusAmountAfterSave, setFocusAmountAfterSave] = useState(false);
    const [accountId, setAccountId] = useState<string>('');
    const [currencyCode, setCurrencyCode] =
        useState<CurrencyCode>(userCurrencyCode);
    const [categoryId, setCategoryId] = useState<string>('null');
    const [selectedLabelIds, setSelectedLabelIds] = useState<string[]>([]);
    const [notes, setNotes] = useState('');
    const [isSubmitting, setIsSubmitting] = useState(false);
    const share = useTransactionShareDraft({
        transaction: mode === 'edit' ? transaction : null,
        accounts,
        open,
    });
    const [updateAccountBalance, setUpdateAccountBalance] = useState(() => {
        if (typeof window !== 'undefined') {
            const stored = readStoredValue(STORAGE_KEY_UPDATE_BALANCE);
            // Active by default; only an explicit opt-out turns it off.
            return stored === null ? true : stored === 'true';
        }
        return true;
    });

    // Manually created transactions can edit account, amount and currency both on
    // creation and afterwards. Bank-synced and imported ones keep those locked to
    // what the bank reported. A part of a split keeps them locked whatever its
    // source: changing one part's amount or account would leave the split no
    // longer adding up.
    const isSplitPartTransaction = !!transaction?.split_parent_id;
    const canEditAllFields =
        (mode === 'create' || transaction?.source === 'manually_created') &&
        !isSplitPartTransaction;

    // The date is the exception: which month a transaction counts towards is the
    // user's call, not the bank's — a payroll booked on the 27th can belong to
    // next month's budget. Parts of a split stay locked, so the parts keep
    // landing on the same day as the original.
    const canEditDate = !isSplitPartTransaction;

    // The description is editable on every row: a bank's or a file's concept
    // can be renamed to something readable, and a part of a split can say which
    // part it is. The server keeps the text the row arrived with in
    // source_description, which import dedup and rules keep matching on.
    // Only a bank or file row (not one of its parts, which are named on purpose)
    // offers to go back to that text once the field moves off it.
    const sourceDescription =
        mode === 'edit' &&
        transaction?.source !== 'manually_created' &&
        !isSplitPartTransaction
            ? (transaction?.source_description ?? null)
            : null;
    const restorableSourceDescription =
        sourceDescription !== null &&
        description.trim() !== sourceDescription.trim()
            ? sourceDescription.trim()
            : null;

    const signedAmount =
        transactionType === 'income' ? unsignedAmount : -unsignedAmount;

    // Everything Save sends, to tell whether closing would lose any of it. The
    // balance choice is left out: it is remembered the moment it is made.
    const formValues = JSON.stringify([
        transactionDate,
        description.trim(),
        unsignedAmount,
        transactionType,
        currencyCode,
        accountId,
        categoryId,
        [...selectedLabelIds].sort(),
        notes.trim(),
    ]);
    // What the form was filled with, null until the render that shows it.
    const [filledValues, setFilledValues] = useState<string | null>(null);

    if (filledValues === null) {
        setFilledValues(formValues);
    }

    const hasUnsavedChanges = formValues !== filledValues || share.isDirty;

    const contentRef = useRef<HTMLDivElement>(null);
    const focusAfterWarning = useRef<HTMLElement | null>(null);
    // What to do once the user agrees to lose the changes; null while the
    // warning is closed.
    const [pendingLeave, setPendingLeave] = useState<(() => void) | null>(null);

    /**
     * Every way out but a save: closes the dialog and then runs `next`, asking
     * first when there are changes to lose.
     */
    function leave(next?: () => void) {
        // A save on its way can't be discarded any more, and if it fails the
        // form has to be here to try again.
        if (isSubmitting) {
            return;
        }

        // The browser's back, on the warning.
        if (pendingLeave) {
            setPendingLeave(null);

            return;
        }

        const close = () => {
            onOpenChange(false);
            next?.();
        };

        if (!hasUnsavedChanges) {
            close();

            return;
        }

        const focused = document.activeElement;
        focusAfterWarning.current =
            focused instanceof HTMLElement &&
            contentRef.current?.contains(focused)
                ? focused
                : contentRef.current;
        setPendingLeave(() => close);
    }

    // A duplicate is a new transaction, and an archived label can't be
    // assigned anew, so the copy leaves those behind. An effect event, so new
    // labels arriving don't re-run the effect below and reset the form.
    const withoutArchivedLabels = useEffectEvent((labelIds: string[]) => {
        const archivedIds = new Set(
            labels.filter(isArchivedLabel).map((label) => label.id),
        );

        return labelIds.filter((id) => !archivedIds.has(id));
    });

    useEffect(() => {
        function fillFrom(source: ServerTransaction, labelIds: string[]) {
            setDescription(source.description);
            setUnsignedAmount(Math.abs(source.amount));
            setTransactionType(source.amount > 0 ? 'income' : 'expense');
            setCurrencyCode(source.currency_code);
            setCategoryId(source.category_id || 'null');
            setSelectedLabelIds(labelIds);
            setNotes(source.notes || '');
        }

        if (mode === 'edit' && transaction) {
            setTransactionDate(transaction.transaction_date);
            setAccountId(transaction.account_id);
            fillFrom(transaction, labelIdsOf(transaction));
        } else if (mode === 'create' && open) {
            const today = todayDateString();
            setTransactionDate(today);
            setDescription('');
            setUnsignedAmount(0);
            setTransactionType('expense');
            setExpanded(false);
            setShowDateField(false);
            defaultDate.current = today;
            const availableAccounts = filterTransactionalAccounts(accounts);
            // The chip always opens filled in: the duplicated transaction's
            // account wins, then the account being read, then the one the last
            // manual transaction went to, then simply the first. Pre-filling is
            // fine because the chip shows what it picked — it is hiding it
            // that would not be.
            const initialAccount =
                availableAccounts.find(
                    (account) => account.id === duplicateFrom?.account_id,
                ) ??
                availableAccounts.find(
                    (account) => account.id === initialAccountId,
                ) ??
                availableAccounts.find(
                    (account) =>
                        account.id ===
                        readStoredValue(STORAGE_KEY_LAST_ACCOUNT),
                ) ??
                availableAccounts[0];
            setAccountId(initialAccount?.id ?? '');
            defaultAccountId.current = initialAccount?.id ?? '';
            setCurrencyCode(initialAccount?.currency_code ?? userCurrencyCode);
            setCategoryId('null');
            setSelectedLabelIds([]);
            setNotes('');
            if (duplicateFrom) {
                fillFrom(
                    duplicateFrom,
                    withoutArchivedLabels(labelIdsOf(duplicateFrom)),
                );
            }
            isDuplicate.current = !!duplicateFrom;
            defaultCategoryId.current = duplicateFrom?.category_id || 'null';
        }

        setFilledValues(null);
    }, [
        mode,
        transaction,
        open,
        accounts,
        initialAccountId,
        userCurrencyCode,
        duplicateFrom,
    ]);

    useEffect(() => {
        if (!focusAmountAfterSave || isSubmitting) {
            return;
        }

        // The amount is disabled while the save is in flight, and focusing a
        // disabled input does nothing, so this waits for the render that
        // enables it again.
        amountInputRef.current?.focus();
        setFocusAmountAfterSave(false);
    }, [focusAmountAfterSave, isSubmitting]);

    function checkAndApplyAutomationRules() {
        // A duplicate already carries the category, labels and notes the user
        // settled on for the original, so a rule has nothing left to decide.
        if (
            mode !== 'create' ||
            isDuplicate.current ||
            automationRules.length === 0
        ) {
            return {
                categoryId: null,
                labelIds: [] as string[],
                matchedLabels: [] as Label[],
                notes: null,
                ruleName: null,
            };
        }

        const result = evaluateRulesForNewTransaction(
            {
                description: description.trim(),
                amount: toMajorUnits(
                    signedAmount,
                    accounts.find((acc) => acc.id === accountId)
                        ?.currency_code ?? userCurrencyCode,
                ),
                transaction_date: transactionDate,
                account_id: accountId,
                notes: notes.trim() || undefined,
            },
            automationRules,
            categories,
            accounts,
            banks,
        );

        if (!result) {
            return {
                categoryId: null,
                labelIds: [] as string[],
                matchedLabels: [] as Label[],
                notes: null,
                ruleName: null,
            };
        }

        let finalNotes = notes.trim();

        if (result.note) {
            finalNotes = appendNoteIfNotPresent(
                finalNotes || undefined,
                result.note,
            );
        }

        return {
            categoryId: result.categoryId,
            labelIds: result.labelIds || [],
            matchedLabels: result.labels || [],
            notes: finalNotes || null,
            ruleName: result.rule.title,
        };
    }

    /**
     * Keep the amount the user typed at face value when the scale changes:
     * 10.50 EUR becomes 10.50 BTC, not 0.00001050 of one.
     */
    function handleCurrencyChange(nextCurrencyCode: CurrencyCode) {
        setUnsignedAmount((current) =>
            toMinorUnits(toMajorUnits(current, currencyCode), nextCurrencyCode),
        );
        setCurrencyCode(nextCurrencyCode);
    }

    /**
     * The currency follows the account: picking an account is the clearest
     * statement of what the transaction is in, so it wins over an earlier pick
     * in the currency field. Changing only the currency afterwards keeps it.
     */
    function handleAccountChange(nextAccountId: string) {
        setAccountId(nextAccountId);

        const nextCurrencyCode = accounts.find(
            (account) => account.id === nextAccountId,
        )?.currency_code;

        if (nextCurrencyCode) {
            handleCurrencyChange(nextCurrencyCode);
        }
    }

    /**
     * Whether the account the transaction leaves or the one it lands on has a
     * balance this edit may move. An account missing from the list is left
     * for the server to decide.
     */
    function editTouchesOwnedBalance(originalAccountId: string): boolean {
        return [originalAccountId, accountId].some((id) => {
            const account = accounts.find((acc) => acc.id === id);

            return account === undefined || ownsBalanceUpdates(account);
        });
    }

    function handleUpdateBalanceChange(checked: boolean) {
        setUpdateAccountBalance(checked);
        writeStoredValue(STORAGE_KEY_UPDATE_BALANCE, String(checked));
    }

    /**
     * A rule filled the category in while those fields were hidden, so the
     * toast names the category it picked and carries both ways out of it.
     */
    function notifyRuleCategorized(
        created: ServerTransaction,
        category: Category,
        balanceWasUpdated: boolean,
    ) {
        toast.success(__('Transaction saved'), {
            description: __('A rule categorized it as :category', {
                category: category.name,
            }),
            closeButton: true,
            duration: 10000,
            ...(onRequestEdit
                ? {
                      action: {
                          label: __('Change category'),
                          onClick: () => onRequestEdit(created),
                      },
                  }
                : {}),
            cancel: {
                label: __('Undo'),
                onClick: async () => {
                    await transactionSyncService.delete(created.id, {
                        updateBalance: balanceWasUpdated,
                    });
                    refreshPageAfterWrite();
                },
            },
        });
    }

    /** Focuses the note with the caret at the end of what is already there. */
    function openNotes() {
        const textarea = notesRef.current;

        if (textarea) {
            textarea.focus();
            textarea.setSelectionRange(
                textarea.value.length,
                textarea.value.length,
            );
        }
    }

    async function handleSubmit(e: React.FormEvent) {
        e.preventDefault();
        await save(false);
    }

    /**
     * `addAnother` keeps the dialog open for the next entry: the account, date
     * and type carry over, the amount and the prose do not.
     */
    async function save(addAnother: boolean) {
        if (!description.trim()) {
            toast.error(__('Description is required'));
            return;
        }

        if (canEditAllFields) {
            if (unsignedAmount === 0) {
                toast.error(__('Amount is required'));
                return;
            }
            if (!accountId) {
                toast.error(__('Account is required'));
                return;
            }
            if (!transactionDate) {
                toast.error(__('Date is required'));
                return;
            }
        }

        setIsSubmitting(true);
        try {
            const trimmedDescription = description.trim();

            if (mode === 'create') {
                const ruleResult = checkAndApplyAutomationRules();

                let finalCategoryId = categoryId === 'null' ? null : categoryId;
                let finalNotes = notes.trim();
                let finalLabelIds = [...selectedLabelIds];

                if (ruleResult.categoryId && !finalCategoryId) {
                    finalCategoryId = ruleResult.categoryId;
                }
                if (ruleResult.notes) {
                    finalNotes = ruleResult.notes;
                }
                if (
                    ruleResult.labelIds.length > 0 &&
                    finalLabelIds.length === 0
                ) {
                    finalLabelIds = [...ruleResult.labelIds];
                }

                const finalDescription = trimmedDescription;
                const finalNotesValue = finalNotes || null;

                const selectedAccount = accounts.find(
                    (acc) => acc.id === accountId,
                );
                if (!selectedAccount) {
                    throw new Error(__('Selected account not found'));
                }

                // A connected account's balance is the bank's to report and a
                // credit card has none, so the undo below
                // must not try to reverse one either.
                const balanceWasUpdated =
                    ownsBalanceUpdates(selectedAccount) && updateAccountBalance;

                const createdTransaction = await transactionSyncService.create(
                    {
                        user_id: '00000000-0000-0000-0000-000000000000',
                        account_id: accountId,
                        category_id: finalCategoryId,
                        description: finalDescription,
                        transaction_date: transactionDate,
                        amount: signedAmount,
                        currency_code: currencyCode,
                        notes: finalNotesValue,
                        creditor_name: null,
                        debtor_name: null,
                        source: 'manually_created' as const,
                        label_ids:
                            finalLabelIds.length > 0
                                ? finalLabelIds
                                : undefined,
                    },
                    { updateBalance: balanceWasUpdated },
                );

                const updatedCategory = finalCategoryId
                    ? categories.find(
                          (category) => category.id === finalCategoryId,
                      ) || null
                    : null;

                const transactionLabels = labels.filter((l) =>
                    finalLabelIds.includes(l.id),
                );

                const newTransaction: ServerTransaction = {
                    ...createdTransaction,
                    description: trimmedDescription,
                    notes: finalNotes || null,
                    category: updatedCategory,
                    account: selectedAccount,
                    bank: selectedAccount.bank?.id
                        ? banks.find((b) => b.id === selectedAccount.bank?.id)
                        : undefined,
                    labels: transactionLabels,
                    label_ids: finalLabelIds,
                };

                // The rule only wrote the category when the user had left it
                // alone, which is the case the collapsed form hides.
                const ruleAppliedCategory =
                    ruleResult.categoryId !== null && categoryId === 'null';

                if (!expanded && ruleAppliedCategory && updatedCategory) {
                    notifyRuleCategorized(
                        newTransaction,
                        updatedCategory,
                        balanceWasUpdated,
                    );
                } else {
                    toast.success(__('Transaction created successfully'));
                    if (ruleResult.ruleName) {
                        toast.success(
                            __('Rule ":rule" applied', {
                                rule: ruleResult.ruleName,
                            }),
                        );
                    }
                }

                writeStoredValue(STORAGE_KEY_LAST_ACCOUNT, accountId);

                captureEvent('transaction_created', {
                    source: 'manually_created',
                    origin: isDuplicate.current ? 'duplicate' : origin,
                    expanded,
                    saved_and_added_another: addAnother,
                    account_chip_changed:
                        accountId !== defaultAccountId.current,
                    date_chip_changed: transactionDate !== defaultDate.current,
                    // The chip opens on Uncategorized, or on the duplicated
                    // transaction's category, so anything else is the user's
                    // own pick.
                    category_chip_changed:
                        categoryId !== defaultCategoryId.current,
                    rule_applied_category: ruleAppliedCategory,
                });

                onSuccess(newTransaction);

                isDuplicate.current = false;

                if (addAnother) {
                    setUnsignedAmount(0);
                    setDescription('');
                    // The prose is about this transaction, not the next one;
                    // the category is a bucket a batch tends to share.
                    setNotes('');
                    setFilledValues(null);
                    setFocusAmountAfterSave(true);
                } else {
                    onOpenChange(false);
                }
            } else {
                if (!transaction) {
                    return;
                }

                const selectedCategoryId =
                    categoryId === 'null' ? null : categoryId;
                const trimmedNotes = notes.trim();
                const trimmedDescription = description.trim();

                const updateData: {
                    category_id: string | null;
                    notes: string | null;
                    description: string;
                    label_ids?: string[];
                    amount?: number;
                    transaction_date?: string;
                    account_id?: string;
                    currency_code?: string;
                    ownership_percentage?: number | null;
                } = {
                    category_id: selectedCategoryId,
                    notes: trimmedNotes || null,
                    description: trimmedDescription,
                    label_ids: selectedLabelIds,
                    ...share.changes(),
                };

                const editedAccount = accounts.find(
                    (acc) => acc.id === accountId,
                );

                if (canEditDate) {
                    updateData.transaction_date = transactionDate;
                }

                if (canEditAllFields) {
                    updateData.amount = signedAmount;
                    updateData.account_id = accountId;
                    updateData.currency_code = currencyCode;
                }

                const result = await transactionSyncService.update(
                    transaction.id,
                    updateData,
                    {
                        // Gate on the transaction being editable and on either
                        // side owning its balance, not on the target alone: the
                        // backend adjuster skips the other side per-account, so
                        // this still reverses the old manual account when the
                        // edit moves it onto a connected one or a credit card.
                        // A moved date shifts the days in between by the
                        // amount and leaves today's balance where it was.
                        updateBalance:
                            canEditDate &&
                            updateAccountBalance &&
                            editTouchesOwnedBalance(transaction.account_id),
                    },
                );

                const updatedRecord = await transactionSyncService.getById(
                    transaction.id,
                );
                const updatedCategory = selectedCategoryId
                    ? categories.find(
                          (category) => category.id === selectedCategoryId,
                      ) || null
                    : null;

                const selectedLabels = labels.filter((label) =>
                    selectedLabelIds.includes(label.id),
                );

                const updatedTransaction: ServerTransaction = {
                    ...share.applyTo(transaction),
                    category_id: selectedCategoryId,
                    category: updatedCategory,
                    description: trimmedDescription,
                    notes: trimmedNotes || null,
                    label_ids: selectedLabelIds,
                    labels: selectedLabels,
                    updated_at:
                        updatedRecord?.updated_at ?? transaction.updated_at,
                    ...(canEditDate
                        ? {
                              transaction_date: transactionDate,
                              // The server stamps the source's own date on the
                              // first move, so the hint shows up straight away.
                              source_date: result.source_date ?? null,
                          }
                        : {}),
                    ...(canEditAllFields
                        ? {
                              amount: signedAmount,
                              account_id: accountId,
                              currency_code: currencyCode,
                              account: editedAccount ?? transaction.account,
                              bank: editedAccount?.bank?.id
                                  ? banks.find(
                                        (b) => b.id === editedAccount.bank?.id,
                                    )
                                  : transaction.bank,
                          }
                        : {}),
                };

                toast.success(__('Transaction updated successfully'));
                onSuccess(updatedTransaction);

                if (updatedCategory && !transaction.category_id) {
                    recordManualCategorization();
                }

                if (result.learned_rule) {
                    // The correction already taught the system a forward rule, so
                    // confirm that and offer an instant undo — and skip the
                    // "Create rule" prompt, which would only offer to create a rule
                    // that now exists. Mirrors the transaction-table flow.
                    const ruleId = result.learned_rule.id;

                    toast.success(
                        __(
                            'Learned: similar transactions will be categorized automatically.',
                        ),
                        {
                            closeButton: true,
                            duration: 10000,
                            action: {
                                label: __('Undo'),
                                onClick: () => {
                                    router.delete(destroy(ruleId).url, {
                                        preserveScroll: true,
                                        preserveState: true,
                                    });
                                },
                            },
                        },
                    );
                } else if (
                    selectedCategoryId &&
                    selectedCategoryId !== transaction.category_id &&
                    updatedCategory
                ) {
                    onCategorized?.(
                        updatedTransaction,
                        updatedCategory,
                        'edit_transaction_modal',
                    );
                }
                onOpenChange(false);
            }
        } catch (error) {
            console.error('Failed to save transaction:', error);
            toast.error(
                mode === 'create'
                    ? __('Failed to create transaction')
                    : __('Failed to update transaction'),
            );
        } finally {
            setIsSubmitting(false);
        }
    }

    const selectedAccount = accounts.find((acc) => acc.id === accountId);
    // A connected account's balance is the bank's and a credit card has none,
    // so neither offers to update one.
    const offersBalanceUpdate =
        !selectedAccount || ownsBalanceUpdates(selectedAccount);
    // A new transaction opens on the amount, the description and three chips;
    // everything else waits behind "More options". Editing is untouched.
    const isMinimal = mode === 'create' && !expanded;
    const transactionalAccounts = filterTransactionalAccounts(accounts);
    // An archived account stays selectable while editing a transaction that
    // already sits on it, otherwise the field reads as empty and the user cannot
    // fill it back in.
    const accountOptions =
        selectedAccount?.archived_at &&
        !transactionalAccounts.some((account) => account.id === accountId)
            ? [...transactionalAccounts, selectedAccount]
            : transactionalAccounts;

    // A transaction can hold a currency the picker no longer offers - an imported
    // row, a code since retired - and it stays selectable so the field never
    // reads as empty.
    const currencyOptions: CurrencyOption[] = currencies.accounts.some(
        (currency) => currency.code === currencyCode,
    )
        ? currencies.accounts
        : [...currencies.accounts, { code: currencyCode, name: currencyCode }];

    // Sits inside the amount field, so the label the field already carries is
    // its label too - hence the aria-label rather than a <FormLabel> of its own.
    const currencyPicker = (
        <Select
            name="currency_code"
            value={currencyCode}
            onValueChange={handleCurrencyChange}
            disabled={isSubmitting}
        >
            <SelectTrigger
                id="currency"
                aria-label={__('Currency')}
                data-testid="currency-select"
                className="h-7 w-fit gap-1 rounded-md px-2 text-xs font-medium shadow-none"
            >
                <SelectValue placeholder={__('Select currency')}>
                    {currencyCode}
                </SelectValue>
            </SelectTrigger>
            <SelectContent>
                {currencyOptions.map((currency) => (
                    <SelectItem key={currency.code} value={currency.code}>
                        {`${currency.code} - ${currency.name}`}
                    </SelectItem>
                ))}
            </SelectContent>
        </Select>
    );

    // The date the source gave this row: the stored one once it has been moved,
    // otherwise the day it still sits on. Manual rows have no source to compare
    // against - the user picked every date they ever had.
    const sourceDate =
        transaction && transaction.source !== 'manually_created'
            ? (transaction.source_date ?? transaction.transaction_date)
            : null;

    // Compared against the field rather than against the saved row, so it shows
    // the moment the user types a different date instead of only after saving -
    // which is when knowing what the source said is worth something. Moving the
    // date back onto the source's own day hides it again.
    const movedFromSourceDate =
        sourceDate && sourceDate !== transactionDate
            ? formatTransactionDate(sourceDate, locale)
            : null;

    const editDescription = canEditAllFields
        ? __('Update this transaction.')
        : canEditDate
          ? __(
                'Update the date, description, category and notes for this transaction.',
            )
          : __(
                'Update the description, category and notes for this transaction.',
            );

    const accountName = transaction
        ? accounts.find((account) => account.id === transaction.account_id)
              ?.name
        : undefined;

    const headerCategory =
        categoryId !== 'null'
            ? (categories.find((category) => category.id === categoryId) ??
              null)
            : null;

    // The editable branch mirrors the input, which is unsigned - the toggle owns
    // the sign - while the read-only one mirrors the signed amount it prints.
    const convertedAmount = useConvertedAmount(
        canEditAllFields ? unsignedAmount : (transaction?.amount ?? 0),
        currencyCode,
        selectedAccount?.currency_code,
        transactionDate,
    );
    const formattedConvertedAmount =
        convertedAmount === null || !selectedAccount
            ? null
            : formatAmount(convertedAmount, selectedAccount.currency_code);

    const detailRows = transaction
        ? [
              transaction.creditor_name
                  ? { label: __('Creditor'), value: transaction.creditor_name }
                  : null,
              transaction.debtor_name
                  ? { label: __('Debtor'), value: transaction.debtor_name }
                  : null,
              accountName
                  ? {
                        label: __('Account'),
                        value: transaction.bank?.name
                            ? `${accountName} · ${transaction.bank.name}`
                            : accountName,
                    }
                  : null,
              formattedConvertedAmount
                  ? {
                        label: __('In account currency'),
                        value: formattedConvertedAmount,
                    }
                  : null,
          ].filter((row): row is { label: string; value: string } => !!row)
        : [];

    // What the row says about where it came from: a badge beside the meta
    // line, the name of the disclosure that holds what it brought, and why
    // that cannot be edited.
    const sourceCopy = isSplitPartTransaction
        ? {
              label: __('Part of a split transaction'),
              badge: __('Part of a split'),
              details: __('Split details'),
              locked: __(
                  "These come from the original transaction and can't be changed.",
              ),
              icon: Split,
          }
        : transaction?.source === 'imported'
          ? {
                label: __('Imported from a file'),
                badge: __('From a file'),
                details: __('File details'),
                locked: __("These come from the file and can't be changed."),
                icon: FileText,
            }
          : {
                label: __('Imported from your bank'),
                badge: __('From your bank'),
                details: __('Bank details'),
                locked: __("These come from your bank and can't be changed."),
                icon: Landmark,
            };
    const SourceIcon = sourceCopy.icon;

    const splitAction = mode === 'edit' &&
        onSplit &&
        transaction &&
        canSplit(transaction) && (
            <Button
                type="button"
                variant="ghost"
                size="sm"
                className={INLINE_ACTION_CLASS}
                onClick={() => leave(() => onSplit(transaction))}
                disabled={isSubmitting}
                data-testid="split-transaction"
            >
                <Split />
                {__('Split across categories')}
            </Button>
        );

    // Edit is where we already are; every other action leaves the dialog.
    const rowMenuActions =
        mode === 'edit' && transaction && rowActions
            ? getTransactionRowActions({ transaction, ...rowActions })
                  .filter((action) => action.id !== 'edit')
                  .map((action) => ({
                      ...action,
                      onSelect: () => leave(action.onSelect),
                  }))
            : [];

    // On a bank or imported row the description is the dialog's title: it
    // names the transaction, so it reads as one and wraps whole - bank
    // descriptions are long and an ellipsis hid the useful half. It stays one
    // line of text: Enter submits, as it does in an input. The dashed
    // underline says it can be renamed where there is no hover to tell.
    const descriptionField = canEditAllFields ? (
        <div className="space-y-2">
            <FormLabel htmlFor="description">{__('Description')}</FormLabel>
            <Input
                id="description"
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                placeholder={__('Transaction description')}
                disabled={isSubmitting}
                required
            />
        </div>
    ) : (
        <div>
            <FormLabel htmlFor="description" className="sr-only">
                {__('Description')}
            </FormLabel>
            {/* The textarea shares its grid cell with a hidden copy of its text, so
                the browser keeps it as tall as the text at any width or font;
                CSS field-sizing would do, but Firefox lacks it. The copy ends in
                a space so that an empty one is still a line tall. */}
            <div className="-mx-2 grid grid-cols-1 *:col-start-1 *:row-start-1">
                <Textarea
                    id="description"
                    rows={1}
                    value={description}
                    onChange={(e) =>
                        setDescription(e.target.value.replace(/\s*\n\s*/g, ' '))
                    }
                    onKeyDown={(e) => {
                        // ⌘/Ctrl+Enter is the save shortcut's, and an Enter that
                        // confirms an IME composition is the keyboard's.
                        if (
                            e.key !== 'Enter' ||
                            e.metaKey ||
                            e.ctrlKey ||
                            e.nativeEvent.isComposing
                        ) {
                            return;
                        }

                        e.preventDefault();

                        if (!e.shiftKey) {
                            formRef.current?.requestSubmit();
                        }
                    }}
                    placeholder={__('Transaction description')}
                    disabled={isSubmitting}
                    required
                    data-testid="transaction-header-description"
                    className={cn(
                        TITLE_TEXT_CLASS,
                        'min-h-0 resize-none border-dashed border-transparent border-b-input bg-transparent shadow-none hover:border-solid hover:border-input focus-visible:border-solid',
                    )}
                />
                <div
                    aria-hidden
                    data-value={description}
                    className={cn(
                        TITLE_TEXT_CLASS,
                        "invisible border whitespace-pre-wrap after:content-[attr(data-value)_'_']",
                    )}
                />
            </div>
        </div>
    );

    // Without a max, Chromium lets the year take six digits, and the server
    // reads "20266-10-01" as 2006-10-01.
    const dateInput = (
        <Input
            id="date"
            type="date"
            max="9999-12-31"
            value={transactionDate}
            onChange={(e) => setTransactionDate(e.target.value)}
            disabled={isSubmitting}
            autoFocus={showDateField}
            required
            className={cn(!isMinimal && 'w-auto')}
        />
    );

    // The collapsed create form's date, revealed from its chip.
    const dateField = (
        <div className="space-y-2">
            <FormLabel htmlFor="date">{__('Date')}</FormLabel>
            {dateInput}
        </div>
    );

    const accountSelectItems = accountOptions.map((account) => (
        <SelectItem key={account.id} value={String(account.id)}>
            {`${account.name} · ${account.currency_code}`}
        </SelectItem>
    ));

    // Empty until the open effect has run, and a date-fns format of that
    // throws rather than rendering.
    const dateChipLabel =
        !transactionDate || transactionDate === todayDateString()
            ? __('Today')
            : formatTransactionDate(transactionDate, locale);

    // The collapsed form's defaults. The account and category ones are the
    // select itself wearing a pill, so picking from them stays one tap.
    const chipsRow = (
        <div className="flex flex-wrap items-center gap-2">
            <Select
                value={accountId}
                onValueChange={handleAccountChange}
                disabled={isSubmitting}
            >
                <SelectTrigger
                    aria-label={__('Account')}
                    data-testid="account-chip"
                    className={cn(
                        CHIP_CLASS,
                        "[&_svg:not([class*='size-'])]:size-3.5",
                    )}
                >
                    <CreditCard />
                    <SelectValue placeholder={__('Select account')}>
                        {accounts.find((account) => account.id === accountId)
                            ?.name ?? __('Select account')}
                    </SelectValue>
                </SelectTrigger>
                <SelectContent>{accountSelectItems}</SelectContent>
            </Select>

            <Button
                type="button"
                variant="outline"
                className={CHIP_CLASS}
                onClick={() => setShowDateField(true)}
                aria-expanded={showDateField}
                disabled={isSubmitting}
                data-testid="date-chip"
            >
                <CalendarDays className="size-3.5" />
                {dateChipLabel}
                {showDateField ? (
                    <ChevronUp className="size-3.5" />
                ) : (
                    <ChevronDown className="size-3.5" />
                )}
            </Button>

            {/* Deliberately opens on Uncategorized: a pre-filled category
                would count as the user's own pick and switch the automation
                rules' categorization off for every hand-typed transaction. */}
            <CategorySelect
                value={categoryId}
                onValueChange={setCategoryId}
                categories={categories}
                disabled={isSubmitting}
                placeholder={__('Uncategorized')}
                // Capped so a long category name truncates inside the pill
                // instead of stretching it into a full-width bar.
                triggerClassName={cn(CHIP_CLASS, 'max-w-40')}
                data-testid="category-chip"
            />

            {/* The bank owns a connected account's balance and a credit card
                has none, so there is nothing here to switch off. */}
            {offersBalanceUpdate && (
                <Button
                    type="button"
                    variant="outline"
                    className={cn(
                        CHIP_CLASS,
                        // Readable without relying on the colour: struck-through
                        // icon and a dashed edge when it is off.
                        !updateAccountBalance && 'border-dashed bg-transparent',
                    )}
                    aria-pressed={updateAccountBalance}
                    onClick={() =>
                        handleUpdateBalanceChange(!updateAccountBalance)
                    }
                    disabled={isSubmitting}
                    data-testid="balance-chip"
                >
                    {updateAccountBalance ? (
                        <CircleDollarSign className="size-3.5" />
                    ) : (
                        <CircleSlash className="size-3.5" />
                    )}
                    {updateAccountBalance
                        ? __('Updates the balance')
                        : __('Leaves the balance alone')}
                </Button>
            )}
        </div>
    );

    // The collapsed form says this with the balance chip instead.
    const balanceRow = selectedAccount?.banking_connection_id ? (
        <p key="balance" className="px-3 py-2.5 text-sm text-muted-foreground">
            {__(
                "This account's balance comes from your bank, so it won't change.",
            )}
        </p>
    ) : (
        offersBalanceUpdate && (
            <SettingsRow
                key="balance"
                label={__('Update account balance')}
                htmlFor="update-balance"
            >
                <Checkbox
                    id="update-balance"
                    checked={updateAccountBalance}
                    onCheckedChange={(checked) =>
                        handleUpdateBalanceChange(checked === true)
                    }
                    disabled={isSubmitting}
                />
            </SettingsRow>
        )
    );

    // What decides where the transaction counts: the month and budget (the
    // date), the account, and how much of it is the user's (my share).
    const countsRows = [
        canEditDate && (
            <SettingsRow key="date" label={__('Date')} htmlFor="date">
                {dateInput}
            </SettingsRow>
        ),
        canEditAllFields && (
            <SettingsRow key="account" label={__('Account')} htmlFor="account">
                <Select
                    value={accountId}
                    onValueChange={handleAccountChange}
                    disabled={isSubmitting}
                >
                    <SelectTrigger
                        id="account"
                        data-testid="account-select"
                        className="w-auto min-w-0"
                    >
                        <SelectValue placeholder={__('Select account')} />
                    </SelectTrigger>
                    <SelectContent>{accountSelectItems}</SelectContent>
                </Select>
            </SettingsRow>
        ),
        share.enabled && (
            <TransactionShareRow
                key="share"
                percentage={share.percentage}
                accountShare={share.accountShare}
                disabled={isSubmitting}
                onOpen={share.openView}
            />
        ),
        canEditAllFields && balanceRow,
    ].filter(Boolean);

    const howItCounts = countsRows.length > 0 && (
        <section className="space-y-2" aria-labelledby="how-it-counts">
            <h3 id="how-it-counts" className="text-sm font-medium">
                {__('How it counts')}
            </h3>
            <SettingsGroup>{countsRows}</SettingsGroup>
            {canEditDate && share.enabled && (
                <p className="text-xs text-muted-foreground">
                    {__(
                        'The date decides which month and budget it counts towards; my share, how much of the amount is yours.',
                    )}
                </p>
            )}
            {movedFromSourceDate && (
                <p
                    className="text-xs text-muted-foreground"
                    data-testid="original-transaction-date"
                >
                    {__('Original date: :date', {
                        date: movedFromSourceDate,
                    })}
                </p>
            )}
        </section>
    );

    const moreOptionsTrigger = (
        <Button
            type="button"
            variant="ghost"
            size="sm"
            className={INLINE_ACTION_CLASS}
            aria-expanded={expanded}
            onClick={() => setExpanded((current) => !current)}
            disabled={isSubmitting}
            data-testid="toggle-more-options"
        >
            {expanded ? <ChevronUp /> : <ChevronDown />}
            {expanded ? __('Fewer options') : __('More options')}
        </Button>
    );

    const organizeFields = (
        <div className="space-y-4">
            <div className="space-y-2">
                <FormLabel htmlFor="category">{__('Category')}</FormLabel>
                <CategorySelect
                    value={categoryId}
                    onValueChange={setCategoryId}
                    categories={categories}
                    disabled={isSubmitting}
                    placeholder={__('Uncategorized')}
                    triggerClassName="w-full"
                    showUncategorized={true}
                    data-testid="category-select"
                />
                {splitAction}
            </div>
            <div className="space-y-2">
                <FormLabel>{__('Labels')}</FormLabel>
                <LabelCombobox
                    value={selectedLabelIds}
                    onValueChange={setSelectedLabelIds}
                    labels={labels}
                    disabled={isSubmitting}
                    placeholder={__('Add labels...')}
                    allowCreate={true}
                    onLabelCreated={onLabelCreated}
                />
            </div>
        </div>
    );

    const notesField = (
        <div className="space-y-2">
            <div className="flex items-center justify-between gap-2">
                <FormLabel htmlFor="notes">{__('Note')}</FormLabel>
                <ShortcutKbd id="transaction-dialog.add-note" />
            </div>
            <Textarea
                id="notes"
                ref={notesRef}
                placeholder={__('Add notes...')}
                value={notes}
                onChange={(e) => setNotes(e.target.value)}
                rows={2}
                disabled={isSubmitting}
                aria-keyshortcuts={addNoteShortcut?.ariaKeyShortcuts}
            />
        </div>
    );

    // A bank or imported row: what it is (amount, name, where and when it
    // came from), the way the list shows it.
    const transactionHeader = transaction && (
        <div className="space-y-1">
            <div className="flex items-center gap-3">
                {headerCategory ? (
                    <CategoryIcon category={headerCategory} className="p-1.5" />
                ) : (
                    <div className="flex size-7 shrink-0 items-center justify-center rounded-full bg-muted">
                        <HelpCircle className="size-3.5 text-muted-foreground" />
                    </div>
                )}
                <AmountDisplay
                    amountInCents={transaction.amount}
                    currencyCode={transaction.currency_code}
                    className="tabular-nums"
                    size="2xl"
                    weight="semibold"
                />
            </div>
            {descriptionField}
            <div
                className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground"
                data-testid="transaction-header-meta"
            >
                <span className="min-w-0 break-words">
                    {[
                        formatTransactionDate(
                            transactionDate || transaction.transaction_date,
                            locale,
                        ),
                        accountName,
                        transaction.bank?.name,
                    ]
                        .filter(Boolean)
                        .join(' · ')}
                </span>
                <Badge variant="secondary">{sourceCopy.badge}</Badge>
            </div>
        </div>
    );

    // What the bank or the file brought, which stays as it came: out of the
    // way until asked for.
    const sourceDetails = transaction && (
        <Collapsible
            // It sits at the bottom of the form: bring what it opens into
            // view, or on a phone it unfolds below the fold, unseen.
            onOpenChange={(isOpen) => {
                if (isOpen) {
                    requestAnimationFrame(() =>
                        sourceDetailsRef.current?.scrollIntoView({
                            block: 'nearest',
                            behavior: 'smooth',
                        }),
                    );
                }
            }}
        >
            <CollapsibleTrigger asChild>
                <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    className={cn('group', INLINE_ACTION_CLASS)}
                    data-testid="transaction-source-details"
                >
                    <ChevronRight className="transition-transform group-data-[state=open]:rotate-90" />
                    {sourceCopy.details}
                </Button>
            </CollapsibleTrigger>
            <CollapsibleContent
                ref={sourceDetailsRef}
                // Clear of the sticky footer when scrolled into view; from sm
                // up the dialog's scroll padding does it.
                className="scroll-mb-20 space-y-2 pt-2 sm:scroll-mb-0"
            >
                <SettingsGroup>
                    {detailRows.map((row) => (
                        <SettingsRow key={row.label} label={row.label}>
                            <span className="truncate text-right">
                                {row.value}
                            </span>
                        </SettingsRow>
                    ))}
                    <SettingsRow label={__('Source')}>
                        <Badge variant="secondary">
                            <SourceIcon />
                            {sourceCopy.label}
                        </Badge>
                    </SettingsRow>
                </SettingsGroup>
                {restorableSourceDescription !== null && (
                    <div
                        className="flex items-start gap-2 text-xs text-muted-foreground"
                        data-testid="original-transaction-description"
                    >
                        <span className="min-w-0 flex-1 break-words">
                            {__('Original: :description', {
                                description: restorableSourceDescription,
                            })}
                        </span>
                        <Button
                            type="button"
                            variant="link"
                            className="h-auto shrink-0 p-0 text-xs"
                            aria-label={__('Restore the original description')}
                            onClick={() =>
                                setDescription(restorableSourceDescription)
                            }
                            disabled={isSubmitting}
                        >
                            {__('Restore')}
                        </Button>
                    </div>
                )}
                <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    <Lock className="size-3" />
                    {sourceCopy.locked}
                </p>
            </CollapsibleContent>
        </Collapsible>
    );

    return (
        <Dialog open={open} onOpenChange={(isOpen) => !isOpen && leave()}>
            <DialogContent
                ref={contentRef}
                className={cn(
                    'focus:outline-none sm:max-w-[525px]',
                    // The form's sticky footer carries the bottom padding, so
                    // nothing shows below it while the form scrolls. The scroll
                    // padding brings a control reached with Tab clear of it
                    // (of a textarea, at least the line being typed).
                    !share.isViewOpen && 'pb-0 sm:scroll-pb-20',
                )}
                // On a bank or imported row the first tabbable element is the
                // description, and focusing it would open the phone's keyboard
                // over the transaction. Focus the dialog itself instead; Tab
                // still reaches the field.
                // Esc steps back from the share view to the form, as its
                // Back does, rather than dropping the whole edit.
                onEscapeKeyDown={(event) => {
                    if (share.isViewOpen) {
                        event.preventDefault();
                        share.closeView();
                    }
                }}
                onOpenAutoFocus={(event) => {
                    if (mode === 'edit' && !canEditAllFields) {
                        event.preventDefault();
                        (event.currentTarget as HTMLElement).focus();
                    }
                }}
            >
                {share.isViewOpen && transaction ? (
                    <TransactionSharePanel
                        transaction={transaction}
                        percentage={share.percentage}
                        accountShare={share.accountShare}
                        accountName={accountName}
                        onApply={share.apply}
                        onPickedChange={share.setHasUnappliedPick}
                        onBack={share.closeView}
                    />
                ) : (
                    <>
                        {/* Editing, the transaction itself is the header: the
                            title only says what the dialog is for. */}
                        <DialogHeader>
                            <DialogTitle
                                className={cn(
                                    mode === 'edit' &&
                                        'text-sm font-medium text-muted-foreground',
                                )}
                            >
                                {mode === 'create'
                                    ? __('Add Transaction')
                                    : __('Edit Transaction')}
                            </DialogTitle>
                            <DialogDescription
                                className={cn(mode === 'edit' && 'sr-only')}
                            >
                                {mode === 'create'
                                    ? __('Create a new transaction.')
                                    : editDescription}
                            </DialogDescription>
                        </DialogHeader>

                        {/* Registered in here so they land on the dialog's layer:
                    the page's shortcuts sleep while it is open. */}
                        <Shortcut
                            id="transaction-dialog.save"
                            onTrigger={() => formRef.current?.requestSubmit()}
                            enabled={!isSubmitting}
                        />
                        <Shortcut
                            id="transaction-dialog.add-note"
                            onTrigger={openNotes}
                            enabled={!isMinimal && !isSubmitting}
                        />

                        <form ref={formRef} onSubmit={handleSubmit}>
                            <div className="space-y-5 pb-4">
                                {canEditAllFields ? (
                                    <>
                                        <div className="space-y-2">
                                            <FormLabel htmlFor="amount">
                                                {__('Amount')}
                                            </FormLabel>
                                            {/* Side by side is too tight for the
                                        number on a phone: the toggle, the
                                        currency picker and the amount cannot
                                        share 390px without clipping it, so
                                        they stack until there is room. */}
                                            <div className="flex flex-col items-stretch gap-3 sm:flex-row">
                                                <ToggleGroup
                                                    type="single"
                                                    variant="outline"
                                                    className="w-full sm:w-fit"
                                                    value={transactionType}
                                                    onValueChange={(value) => {
                                                        if (value) {
                                                            setTransactionType(
                                                                value as
                                                                    | 'expense'
                                                                    | 'income',
                                                            );
                                                        }
                                                    }}
                                                    disabled={isSubmitting}
                                                >
                                                    <ToggleGroupItem
                                                        value="expense"
                                                        className="h-11 flex-1 px-4"
                                                        data-testid="transaction-type-expense"
                                                    >
                                                        {__('Expense')}
                                                    </ToggleGroupItem>
                                                    <ToggleGroupItem
                                                        value="income"
                                                        className="h-11 flex-1 px-4"
                                                        data-testid="transaction-type-income"
                                                    >
                                                        {__('Income')}
                                                    </ToggleGroupItem>
                                                </ToggleGroup>
                                                <div className="flex-1">
                                                    <AmountInput
                                                        id="amount"
                                                        ref={amountInputRef}
                                                        value={unsignedAmount}
                                                        // Esc closes without a blur, and
                                                        // what was typed counts.
                                                        commitOnChange
                                                        // A typed minus sign still parses negative even
                                                        // without allowNegative; the toggle owns the sign.
                                                        onChange={(cents) =>
                                                            setUnsignedAmount(
                                                                Math.abs(cents),
                                                            )
                                                        }
                                                        currencyCode={
                                                            currencyCode
                                                        }
                                                        currencySlot={
                                                            currencyPicker
                                                        }
                                                        disabled={isSubmitting}
                                                        required
                                                        className="h-11 text-right text-xl font-semibold tabular-nums md:text-xl"
                                                    />
                                                </div>
                                            </div>
                                            {formattedConvertedAmount && (
                                                <p
                                                    className="text-sm text-muted-foreground"
                                                    data-testid="converted-amount"
                                                >
                                                    {__(
                                                        '≈ :amount in the account currency',
                                                        {
                                                            amount: formattedConvertedAmount,
                                                        },
                                                    )}
                                                </p>
                                            )}
                                        </div>

                                        {descriptionField}

                                        {isMinimal && (
                                            <>
                                                {chipsRow}
                                                {showDateField && dateField}
                                            </>
                                        )}
                                    </>
                                ) : (
                                    transactionHeader
                                )}

                                {!isMinimal && (
                                    <>
                                        {organizeFields}
                                        {notesField}
                                        {howItCounts}
                                    </>
                                )}

                                {!canEditAllFields && sourceDetails}

                                {mode === 'create' && moreOptionsTrigger}
                            </div>

                            {/* Stuck to the bottom, so Save is in reach
                                without scrolling the whole form; the
                                -mx-6 bleed undoes DialogContent's p-6 so it
                                spans the dialog's edges. The dialog's X, Esc
                                and tapping outside close it, so there is no
                                Cancel; Delete lives in the More actions menu. */}
                            <DialogFooter className="sticky bottom-0 -mx-6 border-t bg-background px-6 pt-3 pb-4 sm:z-10">
                                {mode === 'create' && (
                                    <Button
                                        type="button"
                                        variant="outline"
                                        onClick={() => save(true)}
                                        disabled={isSubmitting}
                                        data-testid="submit-and-add-another"
                                    >
                                        {__('Save and add another')}
                                    </Button>
                                )}
                                <Button
                                    type="submit"
                                    disabled={isSubmitting}
                                    data-testid="submit-transaction"
                                    className="w-full sm:w-auto"
                                    aria-keyshortcuts={
                                        saveShortcut?.ariaKeyShortcuts
                                    }
                                >
                                    {isSubmitting
                                        ? __('Saving...')
                                        : mode === 'create'
                                          ? __('Create Transaction')
                                          : __('Save Changes')}
                                    {!isSubmitting && (
                                        <ShortcutKbd id="transaction-dialog.save" />
                                    )}
                                </Button>
                            </DialogFooter>
                        </form>
                        {rowMenuActions.length > 0 && (
                            // Beside the dialog's X, and last in the DOM so it never
                            // takes the focus the dialog opens with. Delete,
                            // duplicate and the rest of the row menu live here.
                            <DropdownMenu>
                                <DropdownMenuTrigger asChild>
                                    <Button
                                        type="button"
                                        variant="ghost"
                                        size="icon"
                                        disabled={isSubmitting}
                                        aria-label={__('More actions')}
                                        data-testid="transaction-more-actions"
                                        className="absolute top-1.5 right-10 size-9 opacity-70 hover:opacity-100 sm:top-2.5 sm:right-11 sm:size-7"
                                    >
                                        <MoreHorizontal />
                                    </Button>
                                </DropdownMenuTrigger>
                                <TransactionRowDropdownMenuContent
                                    align="end"
                                    actions={rowMenuActions}
                                />
                            </DropdownMenu>
                        )}
                    </>
                )}
            </DialogContent>
            <DiscardChangesDialog
                open={open && pendingLeave !== null}
                // Over the share view, back would reach the view's entry first.
                closesOnBack={share.isViewOpen}
                onKeepEditing={() => setPendingLeave(null)}
                onDiscard={() => {
                    focusAfterWarning.current = null;
                    setPendingLeave(null);
                    pendingLeave?.();
                }}
                onRestoreFocus={() => focusAfterWarning.current?.focus()}
            />
        </Dialog>
    );
}
