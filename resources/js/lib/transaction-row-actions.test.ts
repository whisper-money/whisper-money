import { describe, expect, it, vi } from 'vitest';

import { getTransactionRowActions } from '@/lib/transaction-row-actions';
import type { ServerTransaction } from '@/types/transaction';

function transaction(
    overrides: Partial<ServerTransaction> = {},
): ServerTransaction {
    return {
        id: 'txn-1',
        user_id: 'user-1',
        account_id: 'account-1',
        category_id: null,
        description: 'MERCADONA S.A.',
        transaction_date: '2026-08-22',
        amount: -5340,
        currency_code: 'EUR',
        notes: null,
        source: 'enablebanking',
        created_at: '2026-08-22T00:00:00Z',
        updated_at: '2026-08-22T00:00:00Z',
        label_ids: [],
        ...overrides,
    } as ServerTransaction;
}

const handlers = {
    onEdit: () => {},
    onDuplicate: () => {},
    onReEvaluateRules: () => {},
    onAutomate: () => {},
    onDelete: () => {},
    onSplit: () => {},
    onUnsplit: () => {},
    onShare: () => {},
    onAddToRecurringCharge: () => {},
};

describe('getTransactionRowActions', () => {
    it('offers duplicating, splitting and deleting on an ordinary transaction', () => {
        const ids = getTransactionRowActions({
            transaction: transaction(),
            ...handlers,
        }).map((action) => action.id);

        expect(ids).toEqual([
            'edit',
            'duplicate',
            'split',
            'share',
            'add-to-recurring-charge',
            're-evaluate-rules',
            'automate',
            'delete',
        ]);
    });

    it('replaces deleting with merging back on a part of a split', () => {
        const ids = getTransactionRowActions({
            transaction: transaction({ split_parent_id: 'txn-0' }),
            ...handlers,
        }).map((action) => action.id);

        expect(ids).toEqual([
            'edit',
            'share',
            'add-to-recurring-charge',
            're-evaluate-rules',
            'automate',
            'unsplit',
        ]);
        expect(ids).not.toContain('delete');
        expect(ids).not.toContain('split');
        expect(ids).not.toContain('duplicate');
    });

    it('hands the transaction to the duplicate handler', () => {
        const duplicated: ServerTransaction[] = [];
        const source = transaction();

        getTransactionRowActions({
            ...handlers,
            transaction: source,
            onDuplicate: (selected) => duplicated.push(selected),
        })
            .find((action) => action.id === 'duplicate')
            ?.onSelect();

        expect(duplicated).toEqual([source]);
    });

    it('does not offer splitting a transaction of zero', () => {
        const ids = getTransactionRowActions({
            transaction: transaction({ amount: 0 }),
            ...handlers,
        }).map((action) => action.id);

        expect(ids).not.toContain('split');
    });

    it('offers "My share…" right after splitting, with the share that applies', () => {
        const shared: ServerTransaction[] = [];
        const source = transaction({ ownership_percentage: 25 });
        const actions = getTransactionRowActions({
            ...handlers,
            transaction: source,
            onShare: (selected) => shared.push(selected),
        });

        expect(actions.map((action) => action.id).slice(0, 4)).toEqual([
            'edit',
            'duplicate',
            'split',
            'share',
        ]);

        const share = actions.find((action) => action.id === 'share');
        expect(share?.percentage).toBe(25);
        share?.onSelect();
        expect(shared).toEqual([source]);
    });

    it('offers a recurring charge only for money going out with a description', () => {
        for (const overrides of [
            { amount: 5340 },
            { amount: 0 },
            { description: ' ' },
        ]) {
            expect(
                getTransactionRowActions({
                    transaction: transaction(overrides),
                    ...handlers,
                }).map((action) => action.id),
            ).not.toContain('add-to-recurring-charge');
        }
    });

    it('opens the charge a transaction is in, in place of adding it to one', () => {
        const open = vi.fn();
        const recurringPanel = {
            chargeKeyOf: ({ id }: ServerTransaction) =>
                id === 'txn-1' ? 'netflix' : null,
            open,
        };
        const actionsOf = (id: string) =>
            getTransactionRowActions({
                transaction: transaction({ id }),
                ...handlers,
                recurringPanel,
            });

        const inCharge = actionsOf('txn-1');
        expect(inCharge.map((action) => action.id)).not.toContain(
            'add-to-recurring-charge',
        );
        inCharge
            .find((action) => action.id === 'view-recurring-charge')!
            .onSelect();
        expect(open).toHaveBeenCalledWith('netflix');

        expect(actionsOf('txn-2').map((action) => action.id)).toContain(
            'add-to-recurring-charge',
        );
    });
});
