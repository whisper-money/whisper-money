import { RecurringChargeMark } from '@/components/transactions/recurring-charge-mark';
import { chargesByTransactionId } from '@/lib/recurring-charges';
import {
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
} from '@/types/forecast';
import { type ServerTransaction } from '@/types/transaction';
import { type ReactNode, useCallback, useMemo, useState } from 'react';

export interface RecurringChargesPanelState {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** The charge a transaction's mark opened the panel on. */
    highlightedKey: string | null;
    /**
     * The mark after the description of a row that makes up a charge;
     * undefined with the flag off, so the table draws its rows as ever.
     */
    markOf?: (transaction: ServerTransaction) => ReactNode;
    /** The header's "Recurring" button; undefined with the flag off. */
    headerButton?: {
        unreviewedCount: number | undefined;
        onOpen: () => void;
    };
}

/**
 * The Transactions page's "Recurring charges" panel: whether it is open, on
 * which charge, and the mark that opens it from the rows. The charges are
 * looked up by transaction id from one map, built when they change; rows the
 * charges do not name (other spaces', or older than the detector looked at)
 * get no mark.
 */
export function useRecurringChargesPanel(
    recurringCharges: ForecastRecurringCharges | undefined,
    enabled: boolean,
): RecurringChargesPanelState {
    const [open, setOpen] = useState(false);
    const [highlightedKey, setHighlightedKey] = useState<string | null>(null);

    const byTransactionId = useMemo(
        () => chargesByTransactionId(recurringCharges?.charges ?? []),
        [recurringCharges],
    );

    const openOn = useCallback((charge: ForecastRecurringCharge) => {
        setHighlightedKey(charge.key);
        setOpen(true);
    }, []);

    const markOf = useCallback(
        (transaction: ServerTransaction) => {
            const charge = byTransactionId.get(transaction.id);

            return charge ? (
                <RecurringChargeMark charge={charge} onOpen={openOn} />
            ) : null;
        },
        [byTransactionId, openOn],
    );

    return {
        open,
        onOpenChange: setOpen,
        highlightedKey,
        markOf: enabled ? markOf : undefined,
        headerButton: enabled
            ? {
                  unreviewedCount: recurringCharges?.unreviewedCount,
                  onOpen: () => {
                      setHighlightedKey(null);
                      setOpen(true);
                  },
              }
            : undefined,
    };
}
