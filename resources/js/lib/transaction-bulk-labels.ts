import { type Label } from '@/types/label';
import { type ServerTransaction } from '@/types/transaction';

/**
 * Optimistic state for a bulk label change, matching what the server does:
 * `labelIds` join the labels each row carries, and none removes them all.
 *
 * The table renders labels from `label_ids`, not `labels`, so both have to
 * move together or the rows disagree with the ones the next load brings.
 *
 * Rows outside `selectedIds` are returned by reference so memoised rows do not
 * re-render.
 */
export function applyBulkLabels(
    transactions: ServerTransaction[],
    selectedIds: string[],
    labelIds: string[],
    allLabels: Label[],
): ServerTransaction[] {
    const selected = new Set(selectedIds);

    return transactions.map((transaction) => {
        if (!selected.has(transaction.id.toString())) {
            return transaction;
        }

        if (labelIds.length === 0) {
            return { ...transaction, label_ids: [], labels: [] };
        }

        const carriedIds = transaction.label_ids ?? [];
        const addedIds = labelIds.filter((id) => !carriedIds.includes(id));

        return {
            ...transaction,
            label_ids: [...carriedIds, ...addedIds],
            labels: [
                ...(transaction.labels ?? []),
                ...allLabels.filter((label) => addedIds.includes(label.id)),
            ],
        };
    });
}
