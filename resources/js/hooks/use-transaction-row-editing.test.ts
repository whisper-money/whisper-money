import { showAutomatizeToast } from '@/lib/automatize-toast';
import { type Category } from '@/types/category';
import { type Label } from '@/types/label';
import { type ServerTransaction, type Transaction } from '@/types/transaction';
import { act, renderHook } from '@testing-library/react';
import { useState } from 'react';
import { describe, expect, it, vi } from 'vitest';
import {
    mergeUpdatedTransaction,
    replaceWithOriginal,
    replaceWithParts,
    useTransactionRowEditing,
} from './use-transaction-row-editing';

vi.mock('@/lib/posthog', () => ({ captureEvent: vi.fn() }));
vi.mock('@/lib/automatize-toast', () => ({ showAutomatizeToast: vi.fn() }));

function transaction(
    overrides: Partial<ServerTransaction> = {},
): ServerTransaction {
    return {
        id: 'tx-1',
        description: 'Coffee',
        amount: '-350',
        currency_code: 'EUR',
        transaction_date: '2026-10-01',
        account_id: 'account-1',
        category_id: null,
        ...overrides,
    } as ServerTransaction;
}

describe('mergeUpdatedTransaction', () => {
    it('keeps the relations a partial payload leaves out', () => {
        const account = { id: 'account-1', name: 'Main' };
        const category = { id: 'category-1', name: 'Food' };
        const rows = [
            transaction({
                account,
                category,
            } as unknown as Partial<ServerTransaction>),
            transaction({ id: 'tx-2' }),
        ];

        const merged = mergeUpdatedTransaction(rows, {
            ...transaction({ description: 'Tea' }),
            account: undefined,
            category: undefined,
        });

        expect(merged[0].description).toBe('Tea');
        expect(merged[0].account).toBe(account);
        expect(merged[0].category).toBe(category);
        expect(merged[1]).toBe(rows[1]);
    });

    it('takes a category the payload clears', () => {
        const rows = [
            transaction({
                category: { id: 'category-1' },
            } as unknown as Partial<ServerTransaction>),
        ];

        const merged = mergeUpdatedTransaction(rows, {
            ...transaction(),
            category: null,
        } as unknown as ServerTransaction);

        expect(merged[0].category).toBeNull();
    });
});

const ACCOUNT = {
    id: 'account-1',
    name: 'Main',
} as ServerTransaction['account'];

/** A part as the split endpoint answers: no account, bank or category. */
function part(id: string, amount: number, categoryId: string | null = null) {
    return {
        id,
        description: 'Coffee',
        amount,
        currency_code: 'EUR',
        transaction_date: '2026-10-01',
        account_id: 'account-1',
        category_id: categoryId,
        split_parent_id: 'tx-1',
        label_ids: [],
    } as unknown as Transaction;
}

describe('replaceWithParts', () => {
    it('puts the parts where the original was, each knowing the others', () => {
        const rows = [
            transaction({ id: 'before' }),
            transaction({
                account: ACCOUNT,
                category: { id: 'food', name: 'Food' } as never,
                category_id: 'food',
            }),
            transaction({ id: 'after' }),
        ];

        const replaced = replaceWithParts(rows, 'tx-1', [
            part('p1', -200, 'food'),
            part('p2', -150),
        ]);

        expect(replaced.map((row) => row.id)).toEqual([
            'before',
            'p1',
            'p2',
            'after',
        ]);
        expect(replaced[1].account).toBe(ACCOUNT);
        expect(replaced[2].category_id).toBeNull();
        // The original's category object would be wrong for a part that took another.
        expect(replaced[2].category).toBeUndefined();
        expect(
            replaced[1].split_siblings?.map((sibling) => sibling.id),
        ).toEqual(['p1', 'p2']);
    });

    it('leaves rows that never held the original alone', () => {
        const rows = [transaction({ id: 'other' })];

        expect(replaceWithParts(rows, 'tx-1', [part('p1', -350)])).toBe(rows);
    });
});

describe('replaceWithOriginal', () => {
    it('puts the original back where its first part was, the other parts gone', () => {
        const rows = [
            transaction({ id: 'before' }),
            { ...part('p1', -200), account: ACCOUNT } as ServerTransaction,
            transaction({ id: 'between' }),
            part('p2', -150) as ServerTransaction,
        ];

        const replaced = replaceWithOriginal(
            rows,
            transaction({ amount: -350 as never, account: undefined }),
        );

        expect(replaced.map((row) => row.id)).toEqual([
            'before',
            'tx-1',
            'between',
        ]);
        expect(replaced[1].account).toBe(ACCOUNT);
        expect(replaced[1].split_parent_id).toBeNull();
        expect(replaced[1].split_siblings).toBeUndefined();
    });
});

const NO_LABELS: Label[] = [];

function renderEditing(onRowUpdated?: () => void) {
    return renderHook(() => {
        const [rows, setRows] = useState([transaction()]);
        const editing = useTransactionRowEditing({
            initialLabels: NO_LABELS,
            setRows,
            onRowUpdated,
        });

        return { rows, editing };
    });
}

describe('useTransactionRowEditing', () => {
    it('opens the dialog each row action names', () => {
        const { result } = renderEditing();
        const row = result.current.rows[0];

        act(() => result.current.editing.rowActions.onEdit(row));
        act(() => result.current.editing.rowActions.onDuplicate(row));
        act(() => result.current.editing.rowActions.onSplit(row));
        act(() => result.current.editing.rowActions.onUnsplit(row));
        act(() => result.current.editing.rowActions.onDelete(row));
        act(() => result.current.editing.rowActions.onAutomate(row));

        expect(result.current.editing.editTransaction).toBe(row);
        expect(result.current.editing.duplicateTransaction).toBe(row);
        expect(result.current.editing.splitTransaction).toBe(row);
        expect(result.current.editing.unsplitTransaction).toBe(row);
        expect(result.current.editing.deleteTransaction).toBe(row);
        expect(result.current.editing.automateDialogOpen).toBe(true);
        expect(result.current.editing.automateCandidate).toEqual({
            transaction: row,
            category: null,
        });
    });

    it('edits the row in place and tells the page', () => {
        const onRowUpdated = vi.fn();
        const { result } = renderEditing(onRowUpdated);

        act(() =>
            result.current.editing.updateTransaction(
                transaction({ description: 'Tea' }),
            ),
        );

        expect(result.current.rows[0].description).toBe('Tea');
        expect(onRowUpdated).toHaveBeenCalledOnce();
    });

    it('shows a split and its merge back in place, and tells the page', () => {
        const onRowUpdated = vi.fn();
        const { result } = renderEditing(onRowUpdated);

        act(() =>
            result.current.editing.showSplit('tx-1', [
                part('p1', -200),
                part('p2', -150),
            ]),
        );

        expect(result.current.rows.map((row) => row.id)).toEqual(['p1', 'p2']);

        act(() => result.current.editing.showMergedBack(transaction()));

        expect(result.current.rows.map((row) => row.id)).toEqual(['tx-1']);
        expect(onRowUpdated).toHaveBeenCalledTimes(2);
    });

    it('keeps a created label, sorted by name', () => {
        const { result } = renderEditing();

        act(() =>
            result.current.editing.handleLabelCreated({
                id: 'b',
                name: 'Trips',
            } as never),
        );
        act(() =>
            result.current.editing.handleLabelCreated({
                id: 'a',
                name: 'Home',
            } as never),
        );

        expect(
            result.current.editing.labels.map((label) => label.name),
        ).toEqual(['Home', 'Trips']);
    });

    it('confirms a category, unless the user has left', () => {
        const { result, unmount } = renderEditing();
        const { rows, editing } = result.current;
        const categorize = () =>
            editing.handleCategorized(
                rows[0],
                { id: 'food' } as Category,
                'transaction_table',
            );

        act(categorize);
        expect(showAutomatizeToast).toHaveBeenCalledOnce();

        unmount();
        categorize();
        expect(showAutomatizeToast).toHaveBeenCalledOnce();
    });

    it('opens "My share…" on the row', () => {
        const { result } = renderEditing();
        const row = result.current.rows[0];

        act(() => result.current.editing.rowActions.onShare(row));

        expect(result.current.editing.shareTransaction).toBe(row);
    });
});
