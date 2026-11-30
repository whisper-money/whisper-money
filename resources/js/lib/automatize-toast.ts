import { captureEvent } from '@/lib/posthog';
import { __ } from '@/utils/i18n';
import { createElement } from 'react';
import { toast } from 'sonner';

/** Where a transaction was categorized, as the analytics event reports it. */
export type AutomatizeSource =
    | 'transaction_table'
    | 'edit_transaction_modal'
    | 'categorize_flow'
    | 'onboarding';

/**
 * The "Transaction categorized" toast, with a "Create rule" action that opens
 * the rule dialog for that transaction and category.
 */
export function showAutomatizeToast({
    source,
    onAutomatize,
    id,
    duration = 12000,
}: {
    /** Where the categorization happened, for analytics. */
    source: AutomatizeSource;
    onAutomatize: () => void;
    id?: string;
    duration?: number;
}): void {
    toast.success(__('Transaction categorized'), {
        id,
        closeButton: true,
        duration,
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
