import { captureEvent } from '@/lib/posthog';
import { __ } from '@/utils/i18n';
import { createElement } from 'react';
import { type ExternalToast, toast } from 'sonner';

/** Where a transaction was categorized, as the analytics event reports it. */
export type AutomatizeSource =
    | 'transaction_table'
    | 'edit_transaction_modal'
    | 'categorize_flow'
    | 'onboarding';

/** Short: it confirms work done in a row, and sits over the next one. */
const DURATION_MS = 4000;

let current: string | number | undefined;

/** Takes down the "Transaction categorized" toast, if it is up. */
export function dismissAutomatizeToast(): void {
    // Without an id, sonner would dismiss every toast.
    if (current !== undefined) {
        toast.dismiss(current);
        current = undefined;
    }
}

/**
 * The "Transaction categorized" toast, with a "Create rule" action that opens
 * the rule dialog for that transaction and category. There is only ever one: it
 * takes the place of the last. Not by reusing its id, because sonner would keep
 * what was left of a timer the pointer had paused, and lose a toast that
 * arrives while the last one is leaving.
 */
export function showAutomatizeToast({
    source,
    onAutomatize,
    position,
}: {
    /** Where the categorization happened, for analytics. */
    source: AutomatizeSource;
    onAutomatize: () => void;
    position?: ExternalToast['position'];
}): void {
    dismissAutomatizeToast();
    current = toast.success(__('Transaction categorized'), {
        closeButton: true,
        duration: DURATION_MS,
        position,
        action: {
            label: createElement(
                'span',
                {
                    title: __(
                        'Create a rule to categorize future transactions like this one',
                    ),
                },
                __('Create rule'),
            ),
            onClick: () => {
                captureEvent('automation_rule_toast_automatize_clicked', {
                    source,
                });
                onAutomatize();
            },
        },
    });
}
