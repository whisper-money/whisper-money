import { updateCurrent as updateCurrentBalance } from '@/actions/App/Http/Controllers/AccountBalanceController';
import { update as updateAccount } from '@/actions/App/Http/Controllers/Settings/AccountController';
import { AiColumnDetection } from '@/components/ai-column-detection';
import { StepImportColumns } from '@/components/onboarding/step-import-columns';
import { StepImportFailed } from '@/components/onboarding/step-import-failed';
import { StepImportLinkSent } from '@/components/onboarding/step-import-link';
import {
    StepImportPartial,
    type ImportFailure,
} from '@/components/onboarding/step-import-partial';
import {
    importTargets,
    StepImportPickAccount,
} from '@/components/onboarding/step-import-pick-account';
import { StepImportPreview } from '@/components/onboarding/step-import-preview';
import { StepImportProgress } from '@/components/onboarding/step-import-progress';
import {
    StepImportQuickExpenses,
    type QuickExpensesSource,
} from '@/components/onboarding/step-import-quick-expenses';
import { StepImportUpload } from '@/components/onboarding/step-import-upload';
import { StepScreen } from '@/components/onboarding/step-screen';
import { Spinner } from '@/components/ui/spinner';
import { useAiColumnSuggestion } from '@/hooks/use-ai-column-suggestion';
import { isMobileViewport } from '@/hooks/use-mobile';
import { CreatedAccount } from '@/hooks/use-onboarding-state';
import { accountHasBalance } from '@/hooks/use-owns-balance-updates';
import {
    suggestedTransactionMapping,
    TRANSACTION_FIELDS,
} from '@/lib/ai-import-mapping';
import { describeColumns } from '@/lib/column-shape';
import { getCsrfToken } from '@/lib/csrf';
import { detectFileCurrency, newestFileBalance } from '@/lib/file-currency';
import {
    buildMappingReport,
    convertRowsToTransactions,
} from '@/lib/file-parser';
import { saveImportConfig } from '@/lib/import-config-storage';
import { captureEvent } from '@/lib/posthog';
import {
    applyStoredImportConfig,
    applyTransactionSuggestion,
    importTransactions,
    isSupportedImportFile,
    MAX_IMPORT_FILE_BYTES,
    parseImportFile,
    unsupportedFileReason,
    type ParsedImportFile,
} from '@/lib/transaction-import';
import { transactionSyncService } from '@/services/transaction-sync';
import { type SharedData } from '@/types';
import { type Account, type Bank } from '@/types/account';
import { type AutomationRule } from '@/types/automation-rule';
import { type Category } from '@/types/category';
import { type ColumnMapping, type ParsedTransaction } from '@/types/import';
import { type UUID } from '@/types/uuid';
import { toLocalDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import { differenceInCalendarDays } from 'date-fns';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { toast } from 'sonner';

/**
 * The file import as screens of the flow rather than a modal on top of it.
 *
 * The order is the order of the questions: whose money is this, where is the
 * file, did we read it right, is this what you expected. Only the last one
 * writes anything.
 */
type ImportScreen =
    | 'pick-account'
    | 'upload'
    | 'quick-expenses'
    | 'link-sent'
    | 'columns'
    | 'preview'
    | 'importing'
    | 'partial'
    | 'failed';

/** What the step leaves behind that decides the screen after it. */
export interface ImportStepOutcome {
    /**
     * The account just created still has no balance: neither the form nor a
     * file gave it one, so the next screen asks for it.
     */
    needsBalance: boolean;
}

/** Why a file never made it as far as the column step. */
interface FileRejection {
    fileName: string;
    reason: string;
}

interface StepImportTransactionsProps {
    /** The account just created, preselected when there is a choice to make. */
    account: CreatedAccount | undefined;
    /** False on a plan with no bank connections to offer as a way out. */
    canConnectBank?: boolean;
    /**
     * The account an emailed import link was opened for: it wins over the
     * one just created, and goes straight to its file.
     */
    linkedAccountId?: UUID | null;
    /** The monthly spending guessed earlier, in minor units of the user's currency. */
    spendingGuess?: number;
    /** The account just created moved to the currency its file is written in. */
    onAccountCurrencyChanged?: (accountId: UUID, currencyCode: string) => void;
    onComplete: (outcome?: ImportStepOutcome) => void;
}

/**
 * How old the file's newest balance may be and still replace a figure typed
 * today. An older export says less about today than the user just did.
 */
const RECENT_FILE_BALANCE_DAYS = 31;

/**
 * Send a JSON write the way the onboarding forms do; true when it landed. The
 * account update answers a page redirect, which `fetch` would follow with the
 * same PATCH into a 405: it is not followed, and counts as success.
 */
async function sendJson(
    url: string,
    method: 'PATCH' | 'PUT',
    body: Record<string, unknown>,
): Promise<boolean> {
    try {
        const response = await fetch(url, {
            method,
            redirect: 'manual',
            headers: {
                'Content-Type': 'application/json',
                'X-XSRF-TOKEN': getCsrfToken(),
                Accept: 'application/json',
            },
            body: JSON.stringify(body),
        });

        return response.ok || response.type === 'opaqueredirect';
    } catch (error) {
        console.error(`${method} ${url} failed:`, error);

        return false;
    }
}

/**
 * Move a manual account to another currency: the fields the update requires,
 * as the account already has them, with the new code.
 */
function switchAccountCurrency(
    account: Account,
    currencyCode: string,
): Promise<boolean> {
    return sendJson(updateAccount.url(account.id), 'PATCH', {
        name: account.name,
        type: account.type,
        currency_code: currencyCode,
        ...(account.bank ? { bank_id: account.bank.id } : {}),
    });
}

/**
 * Put the newest balance of the file on the owner's today, over the figure
 * typed into the account form (written on that same day). The typed one is an
 * approximation sitting on top of a real history, and it read on the
 * dashboard as a drop that never happened.
 */
function replaceTypedBalance(
    accountId: UUID,
    balance: number,
): Promise<boolean> {
    return sendJson(updateCurrentBalance.url(accountId), 'PUT', { balance });
}

export function StepImportTransactions({
    account,
    canConnectBank = true,
    linkedAccountId = null,
    spendingGuess,
    onAccountCurrencyChanged,
    onComplete,
}: StepImportTransactionsProps) {
    const page = usePage<
        SharedData & {
            accounts: Account[];
            categories: Category[];
            banks: Bank[];
            automationRules: AutomationRule[];
        }
    >();
    const {
        accounts,
        categories,
        banks,
        automationRules,
        locale,
        currencies,
        auth,
    } = page.props;

    const [screen, setScreen] = useState<ImportScreen | null>(null);
    const [quickExpensesSource, setQuickExpensesSource] =
        useState<QuickExpensesSource>('upload');
    const [accountId, setAccountId] = useState<UUID | null>(null);
    const [parsed, setParsed] = useState<ParsedImportFile | null>(null);
    const [rejection, setRejection] = useState<FileRejection | null>(null);
    const [transactions, setTransactions] = useState<ParsedTransaction[]>([]);
    /** Rows the file carried that the mapping could not read, before any import. */
    const [unreadable, setUnreadable] = useState<ImportFailure[]>([]);
    const [failures, setFailures] = useState<ImportFailure[]>([]);
    const [importedCount, setImportedCount] = useState(0);
    const [progress, setProgress] = useState(0);
    /** The last import brought the account's balance in with its rows. */
    const [balanceLanded, setBalanceLanded] = useState(false);
    const [isSwitchingCurrency, setIsSwitchingCurrency] = useState(false);
    const ai = useAiColumnSuggestion();
    const {
        request: requestAi,
        begin: beginAi,
        touch: touchAi,
        afterStoredLayout,
        importedWith,
    } = ai;

    const supportedCurrencies = useMemo(
        () => currencies.accounts.map((currency) => currency.code),
        [currencies],
    );
    const targets = useMemo(() => importTargets(accounts), [accounts]);
    const eligible = useMemo(
        () => targets.filter((target) => target.eligible),
        [targets],
    );
    const selectedAccount = useMemo(
        () => accounts.find((one) => one.id === accountId) ?? null,
        [accounts, accountId],
    );
    /** The account this visit created, which nothing has been written to yet. */
    const isJustCreated =
        selectedAccount !== null && selectedAccount.id === account?.id;

    /**
     * The currency the file says it is in, when that is not the account's.
     * Only offered for the account just created: moving one that already
     * holds amounts would relabel them without converting anything.
     */
    const suggestedCurrency = useMemo(() => {
        if (!parsed || !selectedAccount || !isJustCreated) {
            return null;
        }

        const detected = detectFileCurrency(
            parsed.rows,
            parsed.mapping,
            supportedCurrencies,
            selectedAccount.currency_code,
        );

        return detected && detected !== selectedAccount.currency_code
            ? detected
            : null;
    }, [parsed, selectedAccount, isJustCreated, supportedCurrencies]);

    /**
     * Leave the step, saying whether the account still lacks a balance. A
     * link emailed to finish on a computer is not a way out here: the file is
     * still coming, and a figure typed now would sit on top of it.
     */
    const finish = useCallback(
        (fileBalanceLanded: boolean = balanceLanded) =>
            onComplete({
                needsBalance:
                    isJustCreated &&
                    selectedAccount !== null &&
                    accountHasBalance(selectedAccount) &&
                    !account?.hasBalance &&
                    !fileBalanceLanded,
            }),
        [
            onComplete,
            balanceLanded,
            isJustCreated,
            selectedAccount,
            account?.hasBalance,
        ],
    );

    const handleCurrencySwitch = useCallback(async () => {
        if (!selectedAccount || !suggestedCurrency) {
            return;
        }

        setIsSwitchingCurrency(true);

        if (
            !(await switchAccountCurrency(selectedAccount, suggestedCurrency))
        ) {
            toast.error(
                __("We couldn't change the account currency. Try again."),
            );
            setIsSwitchingCurrency(false);

            return;
        }

        captureEvent('onboarding_import_currency_switched', {
            from: selectedAccount.currency_code,
            to: suggestedCurrency,
        });
        onAccountCurrencyChanged?.(selectedAccount.id, suggestedCurrency);

        // The columns wait for the account to arrive in its new currency: the
        // rows are read in it once they are confirmed.
        router.reload({
            only: ['accounts'],
            onFinish: () => setIsSwitchingCurrency(false),
        });
    }, [selectedAccount, suggestedCurrency, onAccountCurrencyChanged]);

    /**
     * Whether the account this step was opened for has reached the props yet.
     *
     * Not "are there any accounts": a user who connected a bank first arrives
     * here with seven of them already in the props and the one they just typed
     * in missing. Connected accounts are never eligible for a file, so the step
     * read that as nothing to import into and handed itself straight back to
     * the hub — the manual account made, its history never asked for.
     */
    const awaitingAccount =
        account !== undefined && !accounts.some((one) => one.id === account.id);

    // Refresh shared props so the newly created account is available.
    useEffect(() => {
        if (accounts.length === 0 || awaitingAccount) {
            router.reload({
                only: ['accounts', 'categories', 'banks', 'automationRules'],
            });
        }
    }, [accounts.length, awaitingAccount]);

    const openQuickExpenses = useCallback((source: QuickExpensesSource) => {
        setQuickExpensesSource(source);
        setScreen('quick-expenses');
    }, []);

    /**
     * Where the step starts once the account is settled. On a phone, getting a
     * file out of the bank is where most people stop, so the round figures come
     * first and the file is one row away; a computer keeps the file first.
     */
    const openFirstScreen = useCallback(() => {
        if (isMobileViewport()) {
            openQuickExpenses('default');
            return;
        }

        setScreen('upload');
    }, [openQuickExpenses]);

    // Which screen opens the step is a question about the accounts, and they
    // arrive with the reload above — so it is answered once they are here.
    useEffect(() => {
        if (screen !== null || accounts.length === 0 || awaitingAccount) {
            return;
        }

        if (eligible.length === 0) {
            onComplete();
            return;
        }

        const wanted = linkedAccountId ?? account?.id;
        const preselected = eligible.some(
            (target) => target.account.id === wanted,
        )
            ? (wanted as UUID)
            : eligible[0].account.id;

        setAccountId(preselected);

        // An emailed link was opened to import the file, wherever it was opened.
        if (preselected === linkedAccountId) {
            setScreen('upload');
            return;
        }

        // One account is not a question worth asking; more than one is exactly
        // the question the old drawer skipped and got wrong.
        if (eligible.length === 1) {
            openFirstScreen();
            return;
        }

        setScreen('pick-account');
    }, [
        screen,
        accounts.length,
        awaitingAccount,
        eligible,
        account?.id,
        linkedAccountId,
        onComplete,
        openFirstScreen,
    ]);

    /**
     * Ask the AI which column is which for this file. The answer is dropped
     * when another file was picked meanwhile, and leaves alone the fields
     * picked by hand unless the user pressed the button.
     */
    const requestSuggestion = useCallback(
        (read: ParsedImportFile, everything: boolean, token?: number) => {
            const columns = describeColumns(read.headers, read.rows);

            void requestAi<ColumnMapping>({
                kind: 'transaction',
                columns,
                accountId,
                everything,
                token,
                toMapping: (suggestions) =>
                    suggestedTransactionMapping(
                        suggestions,
                        columns,
                        read.mapping.description,
                    ),
                apply: (suggested, keep) =>
                    setParsed((previous) =>
                        previous?.file === read.file
                            ? {
                                  ...previous,
                                  ...applyTransactionSuggestion(
                                      previous,
                                      previous.rows,
                                      suggested,
                                      keep,
                                      locale,
                                  ),
                              }
                            : previous,
                    ),
            });
        },
        [accountId, locale, requestAi],
    );

    const reject = useCallback((fileName: string, reason: string) => {
        setRejection({ fileName, reason });
        setScreen('failed');
    }, []);

    const handleFileSelect = useCallback(
        async (file: File) => {
            if (!isSupportedImportFile(file)) {
                reject(file.name, unsupportedFileReason(file.name));
                return;
            }

            if (file.size > MAX_IMPORT_FILE_BYTES) {
                reject(file.name, __('That file is over 10 MB'));
                return;
            }

            const token = beginAi();

            try {
                const read = await parseImportFile(file, locale);

                if (read.rows.length === 0) {
                    reject(file.name, __('There are no rows in it'));
                    return;
                }

                const stored = accountId
                    ? await applyStoredImportConfig(read, accountId)
                    : null;

                setParsed(stored ?? read);
                setScreen('columns');

                afterStoredLayout(token, stored, TRANSACTION_FIELDS, () =>
                    requestSuggestion(read, false, token),
                );
            } catch (error) {
                reject(
                    file.name,
                    __(
                        error instanceof Error
                            ? error.message
                            : 'Failed to parse file',
                    ),
                );
            }
        },
        [
            accountId,
            locale,
            reject,
            beginAi,
            requestSuggestion,
            afterStoredLayout,
        ],
    );

    const handleMappingChange = useCallback(
        (field: keyof ColumnMapping, column: string | null) => {
            touchAi(field);
            setParsed((previous) =>
                previous
                    ? {
                          ...previous,
                          mapping: { ...previous.mapping, [field]: column },
                      }
                    : previous,
            );
        },
        [touchAi],
    );

    const handleColumnsConfirmed = useCallback(async () => {
        if (!parsed || !selectedAccount) {
            return;
        }

        const rows = convertRowsToTransactions(
            parsed.rows,
            parsed.mapping,
            parsed.dateFormat,
            selectedAccount.currency_code,
            supportedCurrencies,
        );

        if (rows.length === 0) {
            reject(parsed.file.name, __('No transactions we could read'));
            return;
        }

        // What the mapping had to drop, named by the row number in the file, so
        // the partial screen can send the user to the right line of it.
        const report = buildMappingReport(
            parsed.rows,
            parsed.rowNumbers,
            parsed.mapping,
            parsed.dateFormat,
            selectedAccount.currency_code,
            supportedCurrencies,
        );

        setUnreadable(
            report.problems
                .filter((problem) => problem.severity === 'skipped')
                .map((problem) => ({
                    rowNumber: problem.rowNumber,
                    reason: __(problem.faults[0].reason),
                })),
        );

        const duplicates = await transactionSyncService.checkDuplicates(
            selectedAccount.id,
            rows,
        );

        setTransactions(
            rows.map((row, index) => ({
                ...row,
                isDuplicate: duplicates[index],
                selected: !duplicates[index],
            })),
        );

        setScreen('preview');
    }, [parsed, selectedAccount, supportedCurrencies, reject]);

    const handleImport = useCallback(async () => {
        if (!selectedAccount) {
            return;
        }

        const rows = transactions.filter((transaction) => transaction.selected);

        setProgress(0);
        setScreen('importing');

        const { errors, successCount } = await importTransactions({
            account: selectedAccount,
            rows,
            categories,
            accounts,
            banks,
            automationRules,
            onProgress: setProgress,
        });

        // The file's own balance, when it has one, is what the account holds:
        // it lands with the rows, and replaces a figure typed in the form.
        const newest = accountHasBalance(selectedAccount)
            ? newestFileBalance(rows)
            : null;
        const landed = successCount > 0 && newest !== null;
        // A typed figure stays when the file ends long before today: then it
        // is the newer of the two.
        const replacesTypedBalance =
            landed &&
            isJustCreated &&
            account?.hasBalance === true &&
            differenceInCalendarDays(new Date(), toLocalDate(newest.date)) <=
                RECENT_FILE_BALANCE_DAYS;

        if (
            replacesTypedBalance &&
            !(await replaceTypedBalance(selectedAccount.id, newest.balance))
        ) {
            toast.error(
                __(
                    "We couldn't take the balance from the file. Check it on the account page.",
                ),
            );
        }

        setBalanceLanded(landed);

        // Only a mapping that actually brought rows in is worth remembering:
        // an abandoned or failed import would leave a bad layout behind.
        if (successCount > 0 && parsed) {
            void saveImportConfig(selectedAccount.id, {
                columnMapping: parsed.mapping,
                dateFormat: parsed.dateFormat,
                aiSuggested: importedWith(
                    parsed.mapping,
                    'onboarding',
                    'transaction',
                ),
            });
        }

        captureEvent('onboarding_import_completed', {
            transactions_imported: successCount,
            transactions_unreadable: unreadable.length,
            transactions_failed: errors.length,
        });

        // Everything the file offered is in: there is nothing on a results
        // screen the user would do anything about.
        if (errors.length === 0 && unreadable.length === 0) {
            finish(landed);
            return;
        }

        setImportedCount(successCount);
        setFailures([
            ...unreadable,
            ...errors.map((error) => ({
                rowNumber: error.rowNumber,
                reason: error.error,
            })),
        ]);
        setScreen('partial');
    }, [
        selectedAccount,
        transactions,
        categories,
        accounts,
        banks,
        automationRules,
        unreadable,
        finish,
        parsed,
        importedWith,
        isJustCreated,
        account?.hasBalance,
    ]);

    /**
     * Back to the file, with everything the last one produced dropped. The rows
     * already created are not: they are on the server, and the duplicate check
     * on the next preview is what keeps a retry from creating them twice.
     */
    const startOver = useCallback(() => {
        setParsed(null);
        setRejection(null);
        setTransactions([]);
        setUnreadable([]);
        setFailures([]);
        setScreen('upload');
    }, []);

    const importLink = selectedAccount
        ? {
              accountId: selectedAccount.id,
              onSent: () => setScreen('link-sent'),
          }
        : undefined;

    if (screen === null) {
        return (
            <StepScreen align="center">
                <Spinner className="size-6 self-center text-muted-foreground" />
            </StepScreen>
        );
    }

    if (screen === 'pick-account') {
        return (
            <StepImportPickAccount
                targets={targets}
                selectedAccountId={accountId}
                onSelect={setAccountId}
                onContinue={openFirstScreen}
            />
        );
    }

    if (screen === 'upload') {
        return (
            <StepImportUpload
                onFileSelect={handleFileSelect}
                onSkip={() => finish()}
                onQuickExpenses={
                    selectedAccount
                        ? () => openQuickExpenses('upload')
                        : undefined
                }
                importLink={importLink}
            />
        );
    }

    if (screen === 'link-sent') {
        return (
            <StepImportLinkSent
                email={auth.user.email}
                onContinue={() => onComplete()}
                onQuickExpenses={() => openQuickExpenses('upload')}
            />
        );
    }

    if (screen === 'quick-expenses' && selectedAccount) {
        return (
            <StepImportQuickExpenses
                accountId={selectedAccount.id}
                currencyCode={selectedAccount.currency_code}
                spendingGuess={spendingGuess}
                onComplete={() => finish()}
                onUpload={() => setScreen('upload')}
                importLink={importLink}
                source={quickExpensesSource}
            />
        );
    }

    if (screen === 'columns' && parsed) {
        return (
            <StepImportColumns
                fileName={parsed.file.name}
                columnOptions={parsed.columnOptions}
                mapping={parsed.mapping}
                dateFormat={parsed.dateFormat}
                locale={locale}
                onMappingChange={handleMappingChange}
                onConfirm={handleColumnsConfirmed}
                onDifferentFile={startOver}
                currencySuggestion={
                    suggestedCurrency && selectedAccount
                        ? {
                              accountCurrency: selectedAccount.currency_code,
                              fileCurrency: suggestedCurrency,
                              switching: isSwitchingCurrency,
                              onSwitch: handleCurrencySwitch,
                          }
                        : undefined
                }
                aiDetection={
                    <AiColumnDetection
                        status={ai.status(parsed.mapping)}
                        onDetect={() => requestSuggestion(parsed, true)}
                    />
                }
            />
        );
    }

    if (screen === 'preview') {
        return (
            <StepImportPreview
                accountId={selectedAccount?.id ?? null}
                transactions={transactions}
                currencyCode={selectedAccount?.currency_code ?? 'USD'}
                locale={locale}
                onConfirm={handleImport}
                onDifferentFile={startOver}
            />
        );
    }

    if (screen === 'importing') {
        return (
            <StepImportProgress
                accountName={selectedAccount?.name ?? __('your account')}
                imported={progress}
                total={
                    transactions.filter((transaction) => transaction.selected)
                        .length
                }
            />
        );
    }

    if (screen === 'partial') {
        return (
            <StepImportPartial
                importedCount={importedCount}
                failures={failures}
                onContinue={() => finish()}
                onRetry={startOver}
            />
        );
    }

    return (
        <StepImportFailed
            fileName={rejection?.fileName ?? ''}
            reason={rejection?.reason ?? ''}
            onChooseAnother={startOver}
            onConnectBank={canConnectBank ? () => finish() : undefined}
        />
    );
}
