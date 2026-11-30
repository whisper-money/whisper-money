import { saveImportConfig } from '@/lib/import-config-storage';
import { type Account } from '@/types/account';
import { router } from '@inertiajs/react';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { format, subDays } from 'date-fns';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { StepImportTransactions } from './step-import-transactions';

vi.mock('@/contexts/privacy-mode-context', () => ({
    usePrivacyMode: () => ({ isPrivacyModeEnabled: false }),
}));

const {
    captureEvent,
    checkDuplicates,
    convertRowsToTransactions,
    buildMappingReport,
    importTransactions,
    parseImportFile,
    accounts,
    post,
    viewport,
} = vi.hoisted(() => ({
    captureEvent: vi.fn(),
    checkDuplicates: vi.fn(),
    convertRowsToTransactions: vi.fn(),
    buildMappingReport: vi.fn(),
    importTransactions: vi.fn(),
    parseImportFile: vi.fn(),
    accounts: { current: [] as Partial<Account>[] },
    post: vi.fn(),
    viewport: { mobile: false },
}));

vi.mock('@/lib/posthog', () => ({ captureEvent }));

// A computer unless a test says otherwise: a phone opens on the round figures
// and offers the link to a computer.
vi.mock('@/hooks/use-mobile', () => ({
    useIsMobile: () => viewport.mobile,
    isMobileViewport: () => viewport.mobile,
}));

// Only the link request is stubbed; every other call keeps the real client.
vi.mock('axios', async (original) => {
    const axios = (await original<typeof import('axios')>()).default;

    return { default: { ...axios, get: axios.get, post } };
});

vi.mock('@inertiajs/react', () => ({
    router: {
        reload: vi.fn((options?: { onFinish?: () => void }) =>
            options?.onFinish?.(),
        ),
    },
    usePage: () => ({
        props: {
            accounts: accounts.current,
            categories: [],
            banks: [],
            automationRules: [],
            locale: 'en-US',
            currencies: { accounts: [{ code: 'EUR' }, { code: 'USD' }] },
            auth: {
                user: { email: 'ana@example.com', currency_code: 'EUR' },
            },
        },
    }),
}));

vi.mock('@/services/transaction-sync', () => ({
    transactionSyncService: { checkDuplicates },
}));

vi.mock('@/lib/import-config-storage', () => ({
    saveImportConfig: vi.fn(),
    loadImportConfig: vi.fn(async () => null),
}));

vi.mock('@/lib/file-parser', async (original) => ({
    ...(await original<typeof import('@/lib/file-parser')>()),
    convertRowsToTransactions,
    buildMappingReport,
}));

// The reading and the writing are the shared library's job and are covered
// there; what this step owns is the order the screens come in.
vi.mock('@/lib/transaction-import', async (original) => ({
    ...(await original<typeof import('@/lib/transaction-import')>()),
    parseImportFile,
    importTransactions,
    applyStoredImportConfig: vi.fn(async () => null),
}));

const CHECKING: Partial<Account> = {
    id: 'account-1',
    name: 'Everyday account',
    type: 'checking',
    currency_code: 'EUR',
    banking_connection_id: null,
    bank: null,
};

const CONNECTED: Partial<Account> = {
    id: 'account-2',
    name: 'Cuenta Nómina',
    type: 'checking',
    currency_code: 'EUR',
    banking_connection_id: 'connection-1',
    bank: null,
};

const SAVINGS: Partial<Account> = {
    id: 'account-3',
    name: 'Rainy day',
    type: 'savings',
    currency_code: 'EUR',
    banking_connection_id: null,
    bank: null,
};

const ROWS = [
    { transaction_date: '2026-08-14', description: 'Glovo', amount: -2480 },
    { transaction_date: '2026-08-13', description: 'Mercadona', amount: -6240 },
];

function renderStep(
    onComplete = vi.fn(),
    account: Parameters<
        typeof StepImportTransactions
    >[0]['account'] = undefined,
    linkedAccountId: string | null = null,
) {
    const view = render(
        <StepImportTransactions
            account={account}
            linkedAccountId={linkedAccountId}
            onComplete={onComplete}
        />,
    );

    return { ...view, onComplete };
}

/** The account the hub just made, as the step is handed it. */
const JUST_CREATED = {
    id: 'account-9',
    name: 'Cuenta Nomina',
    type: 'checking',
    currencyCode: 'EUR',
} as Parameters<typeof StepImportTransactions>[0]['account'];

async function chooseFile(container: HTMLElement, name = 'movements.csv') {
    const input = container.querySelector(
        'input[type="file"]',
    ) as HTMLInputElement;

    fireEvent.change(input, {
        target: { files: [new File(['date,amount'], name)] },
    });

    await screen.findByText('Did we read it right?');
}

/** Walk from the column step to the preview. */
async function confirmColumns() {
    fireEvent.click(screen.getByText("That's right"));

    await screen.findByText('Use a different file');
}

beforeEach(() => {
    vi.clearAllMocks();
    viewport.mobile = false;
    accounts.current = [CHECKING];
    parseImportFile.mockResolvedValue({
        file: new File([''], 'movements.csv'),
        rows: [{}, {}],
        rowNumbers: [2, 3],
        headers: ['Date', 'Amount'],
        columnOptions: [],
        mapping: {
            transaction_date: 'Date',
            description: 'Concept',
            amount: 'Amount',
            currency: null,
            balance: null,
            creditor_name: null,
            debtor_name: null,
        },
        dateFormat: 'YYYY-MM-DD',
        dateFormatDetected: true,
        dateFormatAmbiguous: false,
    });
    convertRowsToTransactions.mockReturnValue(ROWS);
    buildMappingReport.mockReturnValue({ problems: [] });
    checkDuplicates.mockResolvedValue([false, false]);
    importTransactions.mockResolvedValue({
        imported: [true, true],
        errors: [],
        successCount: 2,
        uncategorizedCount: 0,
    });
});

describe('StepImportTransactions account choice', () => {
    it('does not ask which account when only one can take a file', async () => {
        renderStep();

        expect(await screen.findByText('Bring in your history')).toBeTruthy();
    });

    it('asks which account when more than one can take a file', async () => {
        accounts.current = [CHECKING, SAVINGS];

        renderStep();

        expect(
            await screen.findByText('Which account is this file from?'),
        ).toBeTruthy();
    });

    // A connected account is already being filled by the bank, so a file on top
    // of it is how the same year lands twice.
    it('does not count a connected account as somewhere a file can go', async () => {
        accounts.current = [CHECKING, CONNECTED];

        renderStep();

        expect(await screen.findByText('Bring in your history')).toBeTruthy();
    });

    /**
     * Connect a bank first, then add an account by hand: the props already hold
     * the bank's accounts, so "are there any accounts yet" was true while the
     * one the user just typed in was still missing. None of the bank's can take
     * a file, so the step read that as nothing to import into and handed itself
     * back to the hub — the account made, its history never asked for.
     */
    it('waits for the account it was opened for before giving up on the step', async () => {
        accounts.current = [CONNECTED];

        const { onComplete } = renderStep(vi.fn(), JUST_CREATED);

        await waitFor(() => expect(router.reload).toHaveBeenCalled());
        expect(onComplete).not.toHaveBeenCalled();
    });

    it('opens the upload screen once that account arrives', async () => {
        accounts.current = [CONNECTED, { ...CHECKING, id: 'account-9' }];

        renderStep(vi.fn(), JUST_CREATED);

        expect(await screen.findByText('Bring in your history')).toBeTruthy();
    });
});

describe('StepImportTransactions file handling', () => {
    it('sends an unreadable file to the error screen, not to the columns', async () => {
        const { container } = renderStep();

        await screen.findByText('Bring in your history');

        const input = container.querySelector(
            'input[type="file"]',
        ) as HTMLInputElement;

        fireEvent.change(input, {
            target: { files: [new File(['%PDF'], 'statement.pdf')] },
        });

        expect(await screen.findByText("We can't read that one")).toBeTruthy();
        expect(
            screen.getByText(/PDF is not supported/, { exact: false }),
        ).toBeTruthy();
        expect(parseImportFile).not.toHaveBeenCalled();
    });

    it('shows what the file holds before anything is written', async () => {
        const { container } = renderStep();

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();

        expect(screen.getByText('Glovo')).toBeTruthy();
        expect(importTransactions).not.toHaveBeenCalled();
    });

    // The exit #989 gave the step, now that the step is the screen itself.
    it('lets someone with no file past the step', async () => {
        const { onComplete } = renderStep();

        fireEvent.click(await screen.findByText('Skip for now'));

        expect(onComplete).toHaveBeenCalled();
    });
});

describe('StepImportTransactions importing', () => {
    it('moves on once everything in the file is in', async () => {
        const { container, onComplete } = renderStep();

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();
        fireEvent.click(screen.getByText('Import 2 transactions'));

        await waitFor(() => expect(onComplete).toHaveBeenCalled());
        expect(captureEvent).toHaveBeenCalledWith(
            'onboarding_import_completed',
            {
                transactions_imported: 2,
                transactions_unreadable: 0,
                transactions_failed: 0,
            },
        );
    });

    it('stays on the results when some rows did not make it', async () => {
        importTransactions.mockResolvedValue({
            imported: [true, false],
            errors: [
                {
                    rowNumber: 3,
                    transaction: { date: '', description: '', amount: '' },
                    error: 'Server said no',
                },
            ],
            successCount: 1,
            uncategorizedCount: 0,
        });

        const { container, onComplete } = renderStep();

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();
        fireEvent.click(screen.getByText('Import 2 transactions'));

        expect(await screen.findByText('Continue with 1')).toBeTruthy();
        expect(onComplete).not.toHaveBeenCalled();
    });

    // Rows the mapping had to drop never reach the import, so the count that
    // comes back is clean — and the user would still never hear about them.
    it('reports the rows the file lost on the way in', async () => {
        buildMappingReport.mockReturnValue({
            problems: [
                {
                    rowNumber: 44,
                    severity: 'skipped',
                    faults: [{ reason: 'No date', severity: 'skipped' }],
                },
                {
                    rowNumber: 45,
                    severity: 'skipped',
                    faults: [{ reason: 'No date', severity: 'skipped' }],
                },
            ],
        });

        const { container } = renderStep();

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();
        fireEvent.click(screen.getByText('Import 2 transactions'));

        expect(await screen.findByText('2 rows')).toBeTruthy();
        expect(screen.getByText('Rows 44–45')).toBeTruthy();
    });

    // What #988 fixed: a retry must not create the rows that already made it.
    // They are on the server now, so the duplicate check is what keeps them out.
    it('re-checks for duplicates when a failed import is retried', async () => {
        importTransactions.mockResolvedValue({
            imported: [true, false],
            errors: [
                {
                    rowNumber: 3,
                    transaction: { date: '', description: '', amount: '' },
                    error: 'Server said no',
                },
            ],
            successCount: 1,
            uncategorizedCount: 0,
        });

        const { container } = renderStep();

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();
        fireEvent.click(screen.getByText('Import 2 transactions'));

        fireEvent.click(await screen.findByText('Fix the file and retry'));

        await screen.findByText('Bring in your history');
        checkDuplicates.mockResolvedValue([true, false]);
        await chooseFile(container);
        await confirmColumns();

        expect(screen.getByText('Import 1 transaction')).toBeTruthy();
        expect(screen.getByText(/look like duplicates/)).toBeTruthy();
    });
});

describe('StepImportTransactions remembering the layout', () => {
    it('saves the layout only once the import brought rows in', async () => {
        const { container } = renderStep();

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();

        expect(saveImportConfig).not.toHaveBeenCalled();

        fireEvent.click(screen.getByText('Import 2 transactions'));

        await waitFor(() =>
            expect(saveImportConfig).toHaveBeenCalledWith('account-1', {
                columnMapping: expect.objectContaining({ amount: 'Amount' }),
                dateFormat: 'YYYY-MM-DD',
                aiSuggested: false,
            }),
        );
    });

    it('leaves no layout behind when nothing made it in', async () => {
        importTransactions.mockResolvedValue({
            imported: [false, false],
            errors: [
                { rowNumber: 2, transaction: {}, error: 'No' },
                { rowNumber: 3, transaction: {}, error: 'No' },
            ],
            successCount: 0,
            uncategorizedCount: 0,
        });
        const { container } = renderStep();

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();
        fireEvent.click(screen.getByText('Import 2 transactions'));

        await waitFor(() => expect(importTransactions).toHaveBeenCalled());
        expect(saveImportConfig).not.toHaveBeenCalled();
    });
});

describe('StepImportTransactions without a file', () => {
    it('offers the main expenses instead, on the account the file would go to', async () => {
        renderStep();

        fireEvent.click(
            await screen.findByText(
                'No file? Type last month in round figures',
            ),
        );

        expect(
            await screen.findByText('Last month, in round figures'),
        ).toBeTruthy();
        expect(captureEvent).toHaveBeenCalledWith(
            'onboarding_quick_expenses_opened',
            { source: 'upload' },
        );

        fireEvent.click(screen.getByText('Have the bank file?'));

        expect(await screen.findByText('Bring in your history')).toBeTruthy();
    });

    it('sets the figures against the guess made earlier', async () => {
        render(
            <StepImportTransactions
                account={undefined}
                spendingGuess={200000}
                onComplete={vi.fn()}
            />,
        );

        fireEvent.click(
            await screen.findByText(
                'No file? Type last month in round figures',
            ),
        );

        expect(
            await screen.findByText('of the €2,000 you guessed'),
        ).toBeTruthy();
    });
});

describe('StepImportTransactions on a phone', () => {
    beforeEach(() => {
        viewport.mobile = true;
    });

    it('opens on the round figures, with the file one row away', async () => {
        renderStep();

        expect(
            await screen.findByText('Last month, in round figures'),
        ).toBeTruthy();
        expect(captureEvent).toHaveBeenCalledOnce();
        expect(captureEvent).toHaveBeenCalledWith(
            'onboarding_quick_expenses_opened',
            { source: 'default' },
        );

        fireEvent.click(screen.getByText('Have the bank file?'));

        expect(await screen.findByText('Bring in your history')).toBeTruthy();
    });

    it('still asks which account first when there is a choice', async () => {
        accounts.current = [CHECKING, SAVINGS];

        renderStep();

        fireEvent.click(
            await screen.findByText('Which account is this file from?'),
        );
        fireEvent.click(screen.getByRole('button', { name: 'Continue' }));

        expect(
            await screen.findByText('Last month, in round figures'),
        ).toBeTruthy();
    });

    it('opens the file when an emailed link brought them here', async () => {
        accounts.current = [CHECKING, SAVINGS];

        renderStep(vi.fn(), undefined, 'account-3');

        expect(await screen.findByText('Bring in your history')).toBeTruthy();
    });
});

describe('StepImportTransactions with a link to a computer', () => {
    it('confirms the link and lets the onboarding go on without a file', async () => {
        viewport.mobile = true;
        post.mockResolvedValue({ status: 202 });
        const { onComplete } = renderStep();

        fireEvent.click(
            await screen.findByText('Email me a link to import from there'),
        );

        expect(await screen.findByText('Link sent')).toBeTruthy();
        expect(post).toHaveBeenCalledWith('/onboarding/import-link', {
            account_id: 'account-1',
        });
        expect(captureEvent).toHaveBeenCalledWith(
            'onboarding_import_link_sent',
        );

        fireEvent.click(screen.getByText('Continue for now'));

        expect(onComplete).toHaveBeenCalled();
    });

    it('still offers the main expenses once the link is on its way', async () => {
        viewport.mobile = true;
        post.mockResolvedValue({ status: 202 });
        renderStep();

        fireEvent.click(await screen.findByText('Have the bank file?'));
        fireEvent.click(
            await screen.findByText(
                'Email me a link to import from my computer instead',
            ),
        );
        fireEvent.click(
            await screen.findByText('Type my main expenses instead'),
        );

        expect(
            await screen.findByText('Last month, in round figures'),
        ).toBeTruthy();
    });

    it('opens the file for the account the link was sent for, without asking which', async () => {
        accounts.current = [CHECKING, SAVINGS];

        renderStep(vi.fn(), undefined, 'account-3');

        expect(await screen.findByText('Bring in your history')).toBeTruthy();
        expect(
            screen.queryByText('Which account is this file from?'),
        ).toBeNull();
    });

    it('falls back to asking when the linked account can no longer take a file', async () => {
        accounts.current = [CHECKING, SAVINGS, CONNECTED];

        renderStep(vi.fn(), undefined, 'account-2');

        expect(
            await screen.findByText('Which account is this file from?'),
        ).toBeTruthy();
    });
});

describe('StepImportTransactions balance from the file', () => {
    const OPENED = { ...CHECKING, id: 'account-9' };
    const daysAgo = (days: number) =>
        format(subDays(new Date(), days), 'yyyy-MM-dd');
    const WITH_BALANCES = [
        { ...ROWS[0], transaction_date: daysAgo(3), balance: 148_000 },
        { ...ROWS[1], transaction_date: daysAgo(4), balance: 150_480 },
    ];

    beforeEach(() => {
        accounts.current = [OPENED];
        global.fetch = vi.fn().mockResolvedValue({
            ok: true,
            json: async () => ({}),
        }) as unknown as typeof fetch;
    });

    async function importFile(container: HTMLElement) {
        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();
        fireEvent.click(screen.getByText(/^Import 2/));
    }

    function balanceWrites() {
        return vi
            .mocked(global.fetch)
            .mock.calls.filter(([url]) => String(url).includes('/balance'));
    }

    // The review's dashboard read "-65.8% this month": a figure typed before
    // the import sat on today, on top of the real history the file brought.
    it('puts the newest balance of the file over the one typed in the form', async () => {
        convertRowsToTransactions.mockReturnValue(WITH_BALANCES);

        const { container, onComplete } = renderStep(vi.fn(), {
            ...JUST_CREATED!,
            hasBalance: true,
        });

        await importFile(container);

        await waitFor(() =>
            expect(onComplete).toHaveBeenCalledWith({ needsBalance: false }),
        );
        const writes = balanceWrites();
        expect(writes).toHaveLength(1);
        expect(String(writes[0][0])).toContain(
            '/accounts/account-9/balance/current',
        );
        expect(writes[0][1]?.method).toBe('PUT');
        expect(JSON.parse(String(writes[0][1]?.body))).toEqual({
            balance: 148_000,
        });
    });

    // An export that ends months ago says less about today than the figure
    // the user just typed.
    it('keeps the typed balance when the file ends long before today', async () => {
        convertRowsToTransactions.mockReturnValue([
            { ...ROWS[0], transaction_date: daysAgo(90), balance: 148_000 },
        ]);

        const { container, onComplete } = renderStep(vi.fn(), {
            ...JUST_CREATED!,
            hasBalance: true,
        });

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        await confirmColumns();
        fireEvent.click(screen.getByText(/^Import 1/));

        await waitFor(() =>
            expect(onComplete).toHaveBeenCalledWith({ needsBalance: false }),
        );
        expect(balanceWrites()).toHaveLength(0);
    });

    it('leaves the balance to the file when nothing was typed', async () => {
        convertRowsToTransactions.mockReturnValue(WITH_BALANCES);

        const { container, onComplete } = renderStep(vi.fn(), JUST_CREATED);

        await importFile(container);

        await waitFor(() =>
            expect(onComplete).toHaveBeenCalledWith({ needsBalance: false }),
        );
        expect(balanceWrites()).toHaveLength(0);
    });

    it('asks for the balance when neither the form nor the file gave one', async () => {
        const { container, onComplete } = renderStep(vi.fn(), JUST_CREATED);

        await importFile(container);

        await waitFor(() =>
            expect(onComplete).toHaveBeenCalledWith({ needsBalance: true }),
        );
    });

    it('asks for the balance when the file was skipped', async () => {
        const { onComplete } = renderStep(vi.fn(), JUST_CREATED);

        await screen.findByText('Bring in your history');
        fireEvent.click(screen.getByText('Skip for now'));

        expect(onComplete).toHaveBeenCalledWith({ needsBalance: true });
    });
});

describe('StepImportTransactions currency of the file', () => {
    const OPENED = { ...CHECKING, id: 'account-9' };

    beforeEach(() => {
        accounts.current = [OPENED];
        parseImportFile.mockResolvedValue({
            file: new File([''], 'chase.csv'),
            rows: [
                { Date: '2026-08-14', Concept: 'Coffee', Amount: '-$4.50' },
                { Date: '2026-08-13', Concept: 'Payroll', Amount: '$2,400.00' },
            ],
            rowNumbers: [2, 3],
            headers: ['Date', 'Concept', 'Amount'],
            columnOptions: [],
            mapping: {
                transaction_date: 'Date',
                description: 'Concept',
                amount: 'Amount',
                currency: null,
                balance: null,
                creditor_name: null,
                debtor_name: null,
            },
            dateFormat: 'YYYY-MM-DD',
            dateFormatDetected: true,
            dateFormatAmbiguous: false,
        });
        global.fetch = vi.fn().mockResolvedValue({
            ok: true,
            json: async () => ({}),
        }) as unknown as typeof fetch;
    });

    it('offers to move the account just created to the currency of its file', async () => {
        const onAccountCurrencyChanged = vi.fn();
        const { container } = render(
            <StepImportTransactions
                account={JUST_CREATED}
                onAccountCurrencyChanged={onAccountCurrencyChanged}
                onComplete={vi.fn()}
            />,
        );

        await screen.findByText('Bring in your history');
        await chooseFile(container);

        expect(
            screen.getByText(
                'The amounts in this file look like USD, but the account is in EUR.',
            ),
        ).toBeInTheDocument();

        fireEvent.click(screen.getByText('Use USD for this account'));

        await waitFor(() =>
            expect(onAccountCurrencyChanged).toHaveBeenCalledWith(
                'account-9',
                'USD',
            ),
        );
        const [url, init] = vi.mocked(global.fetch).mock.calls[0];
        expect(String(url)).toContain('/settings/accounts/account-9');
        expect(init?.method).toBe('PATCH');
        expect(JSON.parse(String(init?.body))).toMatchObject({
            currency_code: 'USD',
            name: 'Everyday account',
            type: 'checking',
        });
        expect(router.reload).toHaveBeenCalledWith(
            expect.objectContaining({ only: ['accounts'] }),
        );
    });

    // The update answers with a redirect to the accounts page; followed with
    // the same PATCH it was a 405, and the switch read as failed.
    it('takes the redirect the update answers with as success', async () => {
        global.fetch = vi.fn().mockResolvedValue({
            ok: false,
            status: 0,
            type: 'opaqueredirect',
        }) as unknown as typeof fetch;
        const onAccountCurrencyChanged = vi.fn();
        const { container } = render(
            <StepImportTransactions
                account={JUST_CREATED}
                onAccountCurrencyChanged={onAccountCurrencyChanged}
                onComplete={vi.fn()}
            />,
        );

        await screen.findByText('Bring in your history');
        await chooseFile(container);
        fireEvent.click(screen.getByText('Use USD for this account'));

        await waitFor(() =>
            expect(onAccountCurrencyChanged).toHaveBeenCalledWith(
                'account-9',
                'USD',
            ),
        );
        expect(vi.mocked(global.fetch).mock.calls[0][1]?.redirect).toBe(
            'manual',
        );
    });

    // Relabelling an account that already holds amounts would turn its euros
    // into dollars without converting anything.
    it('says nothing for an account that was not just created', async () => {
        accounts.current = [CHECKING];
        const { container } = renderStep();

        await screen.findByText('Bring in your history');
        await chooseFile(container);

        expect(
            screen.queryByText('Use USD for this account'),
        ).not.toBeInTheDocument();
    });
});
