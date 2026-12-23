import { type SharedData } from '@/types';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';

/**
 * The server lists at most ten issues (BANK_CONNECTION_ISSUES_LIMIT), so a
 * full list may stand for more: past nine the count reads "9+".
 */
const MAX_COUNT = 9;

export interface ConnectionsNeedingAction {
    count: string;
    /** The count with what it means, for assistive tech and tooltips. */
    label: string;
}

/**
 * How many connections stopped syncing until the user acts, for the
 * navigation. Null when there are none. Dismissing the banner does not clear
 * it: only fixing the connections does.
 */
export function useConnectionsNeedingAction(): ConnectionsNeedingAction | null {
    const issues = usePage<SharedData>().props.bankConnectionIssues ?? [];

    if (issues.length === 0) {
        return null;
    }

    const count =
        issues.length > MAX_COUNT ? `${MAX_COUNT}+` : String(issues.length);

    return { count, label: __('Action required: :count', { count }) };
}
