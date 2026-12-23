/** The wording of one bulk action for each kind of selection. */
export interface BulkSelectionTitles {
    /** Every row matching the filters is selected. */
    all: () => string;
    one: () => string;
    many: (count: number) => string;
}

/**
 * What a bulk action's picker says it reaches: one row, :count rows, or every
 * row matching the filters. Each kind is a function, so the strings stay
 * literal `__()` calls at the caller.
 */
export function bulkSelectionTitle(
    count: number,
    isSelectingAll: boolean,
    titles: BulkSelectionTitles,
): string {
    if (isSelectingAll) {
        return titles.all();
    }

    return count === 1 ? titles.one() : titles.many(count);
}
