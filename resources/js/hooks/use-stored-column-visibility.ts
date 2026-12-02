import {} from '@/lib/table-features';
import { type ColumnVisibilityState } from '@tanstack/react-table';
import { type Dispatch, type SetStateAction, useEffect, useState } from 'react';

const COLUMN_VISIBILITY_KEY = 'transactions-column-visibility';

const DEFAULT_COLUMN_VISIBILITY: ColumnVisibilityState = {
    account: true,
    creditor_name: false,
    debtor_name: false,
    labels: true,
    notes: false,
};

function readColumnVisibility(): ColumnVisibilityState {
    if (typeof window === 'undefined') {
        return DEFAULT_COLUMN_VISIBILITY;
    }

    try {
        const stored = localStorage.getItem(COLUMN_VISIBILITY_KEY);
        if (stored) {
            return { ...DEFAULT_COLUMN_VISIBILITY, ...JSON.parse(stored) };
        }
    } catch (error) {
        console.error(
            'Failed to load column visibility from localStorage:',
            error,
        );
    }
    return DEFAULT_COLUMN_VISIBILITY;
}

/**
 * The columns the user chose to show, one setting for every transactions
 * table, kept in localStorage.
 */
export function useStoredColumnVisibility(): [
    ColumnVisibilityState,
    Dispatch<SetStateAction<ColumnVisibilityState>>,
] {
    const [columnVisibility, setColumnVisibility] =
        useState<ColumnVisibilityState>(readColumnVisibility);

    useEffect(() => {
        try {
            localStorage.setItem(
                COLUMN_VISIBILITY_KEY,
                JSON.stringify(columnVisibility),
            );
        } catch (error) {
            console.error(
                'Failed to save column visibility to localStorage:',
                error,
            );
        }
    }, [columnVisibility]);

    return [columnVisibility, setColumnVisibility];
}
