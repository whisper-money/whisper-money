import { PrivacyModeProvider } from '@/contexts/privacy-mode-context';
import {
    type TransactionRowEditing,
    useTransactionRowEditing,
} from '@/hooks/use-transaction-row-editing';
import { transactionSyncService } from '@/services/transaction-sync';
import { type Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';
import {
    fireEvent,
    render,
    screen,
    waitFor,
    within,
} from '@testing-library/react';
import { useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { TransactionRowDialogs } from './transaction-row-dialogs';

vi.mock('@/hooks/use-locale', () => ({ useLocale: () => 'en-US' }));

vi.mock('@/services/transaction-sync', () => ({
    transactionSyncService: { split: vi.fn(), unsplit: vi.fn() },
}));

vi.mock('sonner', () => ({ toast: { error: vi.fn(), success: vi.fn() } }));

// Only the split and merge dialogs are under test; the others have tests of
// their own and would only add their dependencies here.
vi.mock('@/components/transactions/edit-transaction-dialog', () => ({
    EditTransactionDialog: () => null,
}));
vi.mock('@/components/transactions/transaction-share-dialog', () => ({
    TransactionShareDialog: () => null,
}));
vi.mock('@/components/automation-rules/automate-categorization-dialog', () => ({
    AutomateCategorizationDialog: () => null,
}));
vi.mock('@/components/automation-rules/post-save-apply-rule-prompt', () => ({
    PostSaveApplyRulePrompt: () => null,
}));

const ORIGINAL = {
    id: 'original',
    description: 'CORNER SHOP',
    amount: -4000,
    currency_code: 'USD',
    transaction_date: '2026-12-19',
    account_id: 'checking',
    category_id: null,
    label_ids: [],
} as unknown as ServerTransaction;

const PART = {
    ...ORIGINAL,
    id: 'part-1',
    amount: -2500,
    split_parent_id: 'original',
    split_siblings: [
        {
            id: 'part-1',
            split_parent_id: 'original',
            category_id: null,
            amount: -2500,
        },
        {
            id: 'part-2',
            split_parent_id: 'original',
            category_id: null,
            amount: -1500,
        },
    ],
} as unknown as ServerTransaction;

// Stable across renders, as a table's are: the hook syncs its labels to them.
const NO_LABELS: Label[] = [];

/**
 * The dialogs as a table mounts them, over rows it holds and draws: the
 * button stands in for the row menu that opens one.
 */
function Harness({
    initialRows,
    open,
    onSplitChanged,
}: {
    initialRows: ServerTransaction[];
    open: (editing: TransactionRowEditing) => void;
    onSplitChanged: () => void;
}) {
    const [rows, setRows] = useState(initialRows);
    const editing = useTransactionRowEditing({
        initialLabels: NO_LABELS,
        setRows,
    });

    return (
        <>
            <button onClick={() => open(editing)}>open dialog</button>
            <ul data-testid="rows">
                {rows.map((row) => (
                    <li key={row.id}>
                        {row.id} {row.amount}
                    </li>
                ))}
            </ul>
            <TransactionRowDialogs
                editing={editing}
                categories={[]}
                accounts={[]}
                banks={[]}
                automationRules={[]}
                onDuplicated={vi.fn()}
                onSplitChanged={onSplitChanged}
                onRuleApplied={vi.fn()}
            />
        </>
    );
}

function renderDialogs(
    initialRows: ServerTransaction[],
    open: (editing: TransactionRowEditing) => void,
) {
    const onSplitChanged = vi.fn();

    render(
        <PrivacyModeProvider>
            <Harness
                initialRows={initialRows}
                open={open}
                onSplitChanged={onSplitChanged}
            />
        </PrivacyModeProvider>,
    );
    fireEvent.click(screen.getByText('open dialog'));

    return { onSplitChanged };
}

const drawnRows = () =>
    within(screen.getByTestId('rows'))
        // Hidden while a dialog is open over them.
        .getAllByRole('listitem', { hidden: true })
        .map((item) => item.textContent);

/** Types each part's amount; `AmountInput` commits it on blur. */
async function fillSplit(amounts: string[]) {
    await screen.findByText('Split transaction');

    amounts.forEach((amount, index) => {
        const field = document.getElementById(`split-amount-${index}`)!;

        fireEvent.change(field, { target: { value: amount } });
        fireEvent.blur(field);
    });
}

const SECOND_PART = {
    ...PART,
    id: 'part-2',
    amount: -1500,
} as unknown as ServerTransaction;

describe('TransactionRowDialogs', () => {
    const pageReload = vi.fn();

    beforeEach(() => {
        pageReload.mockClear();
        vi.stubGlobal('location', { ...window.location, reload: pageReload });
    });

    afterEach(() => {
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
        vi.mocked(transactionSyncService.split).mockReset();
        vi.mocked(transactionSyncService.unsplit).mockReset();
    });

    it('draws the parts in place of the original as soon as the split is saved', async () => {
        vi.mocked(transactionSyncService.split).mockResolvedValue([
            PART,
            SECOND_PART,
        ]);
        const { onSplitChanged } = renderDialogs([ORIGINAL], (editing) =>
            editing.rowActions.onSplit(ORIGINAL),
        );

        await fillSplit(['25', '15']);
        fireEvent.click(screen.getByTestId('submit-split'));

        await waitFor(() =>
            expect(drawnRows()).toEqual(['part-1 -2500', 'part-2 -1500']),
        );
        expect(transactionSyncService.split).toHaveBeenCalledWith(
            'original',
            expect.any(Array),
        );
        expect(onSplitChanged).toHaveBeenCalledOnce();
        expect(screen.queryByText('Split transaction')).not.toBeInTheDocument();
        expect(pageReload).not.toHaveBeenCalled();
    });

    it('draws the original in place of its parts as soon as it is merged back', async () => {
        vi.mocked(transactionSyncService.unsplit).mockResolvedValue(ORIGINAL);
        const { onSplitChanged } = renderDialogs(
            [PART, SECOND_PART],
            (editing) => editing.rowActions.onUnsplit(PART),
        );

        fireEvent.click(await screen.findByRole('button', { name: /^Merge$/ }));

        await waitFor(() => expect(drawnRows()).toEqual(['original -4000']));
        expect(transactionSyncService.unsplit).toHaveBeenCalledWith('part-1', [
            'part-1',
            'part-2',
        ]);
        expect(onSplitChanged).toHaveBeenCalledOnce();
        expect(pageReload).not.toHaveBeenCalled();
    });

    it('keeps the rows as they were when the split is refused', async () => {
        vi.mocked(transactionSyncService.split).mockRejectedValue(
            new Error('refused'),
        );
        vi.spyOn(console, 'error').mockImplementation(() => undefined);
        const { onSplitChanged } = renderDialogs([ORIGINAL], (editing) =>
            editing.rowActions.onSplit(ORIGINAL),
        );

        await fillSplit(['25', '15']);
        fireEvent.click(screen.getByTestId('submit-split'));

        await waitFor(() =>
            expect(transactionSyncService.split).toHaveBeenCalled(),
        );
        expect(drawnRows()).toEqual(['original -4000']);
        expect(onSplitChanged).not.toHaveBeenCalled();
        expect(screen.getByText('Split transaction')).toBeInTheDocument();
    });
});
