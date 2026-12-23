import { useLocale } from '@/hooks/use-locale';
import { type TransactionRowAction } from '@/lib/transaction-row-actions';
import { formatSharePercentage } from '@/lib/transaction-share';

/**
 * What a row action's menu item reads, the same in the dropdown and the
 * right-click menu: its icon, its label and, muted at the end, a percentage.
 */
export function TransactionRowActionContent({
    action,
}: {
    action: TransactionRowAction;
}) {
    const locale = useLocale();
    const Icon = action.icon;

    return (
        <>
            {Icon && <Icon aria-hidden />}
            <span className="flex-1">{action.label}</span>
            {action.percentage !== undefined && (
                <span className="ml-auto pl-2 font-mono text-xs text-muted-foreground">
                    {formatSharePercentage(action.percentage, locale)}
                </span>
            )}
        </>
    );
}
