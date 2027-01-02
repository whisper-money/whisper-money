import { store as markSeen } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringViewController';
import { RecurringChargeMark } from '@/components/transactions/recurring-charge-mark';
import { chargesByTransactionId } from '@/lib/recurring-charges';
import { type RecurringPanel } from '@/lib/transaction-row-actions';
import {
    type ForecastRecurringCharge,
    type ForecastRecurringCharges,
} from '@/types/forecast';
import { type ServerTransaction } from '@/types/transaction';
import { router } from '@inertiajs/react';
import {
    type ReactNode,
    useCallback,
    useEffect,
    useMemo,
    useRef,
    useState,
} from 'react';

export interface RecurringChargesPanelState {
    open: boolean;
    onOpenChange: (open: boolean) => void;
    /** The charge a transaction's mark opened the panel on. */
    highlightedKey: string | null;
    /** The charge the panel was asked to show: a new object each time. */
    requestedCharge: { key: string } | null;
    /**
     * The charges that were new when the panel last opened: their rows
     * keep a dot while it is open, though opening it marked them seen.
     * Null until the charges are there.
     */
    newKeys: ReadonlySet<string> | null;
    /** The mark after the description of a row that makes up a charge. */
    markOf: (transaction: ServerTransaction) => ReactNode;
    /** The same, for the row menus. */
    panel: RecurringPanel;
    /** The header's "Recurring" button. */
    headerButton: {
        unreviewedCount: number | undefined;
        onOpen: () => void;
    };
}

/**
 * Marks the charges the panel showed as new as seen, then reloads the
 * charges alone, so the header's count drops. Async: it neither waits for
 * nor cancels the page's own visits, and a failure only leaves them new.
 */
function sendSeen(keys: string[]): void {
    router.post(
        markSeen.url(),
        { keys },
        {
            only: ['recurringCharges'],
            preserveScroll: true,
            preserveState: true,
            async: true,
        },
    );
}

/**
 * The charges new to the user when the panel opened (or when their data
 * came, if it opened first), captured once per opening and sent as seen.
 * They outlive the closing, so the dots stay through its exit animation;
 * the next opening captures them again.
 */
function useNewOnOpen(
    open: boolean,
    recurringCharges: ForecastRecurringCharges | undefined,
): ReadonlySet<string> | null {
    const [newKeys, setNewKeys] = useState<ReadonlySet<string> | null>(null);
    const capturedThisOpening = useRef(false);

    useEffect(() => {
        if (!open) {
            capturedThisOpening.current = false;

            return;
        }

        if (capturedThisOpening.current || recurringCharges === undefined) {
            return;
        }

        capturedThisOpening.current = true;

        const keys = recurringCharges.charges
            .filter((charge) => charge.isNew)
            .map((charge) => charge.key);

        setNewKeys(new Set(keys));

        if (keys.length > 0) {
            sendSeen(keys);
        }
    }, [open, recurringCharges]);

    return newKeys;
}

/**
 * The Transactions page's "Recurring charges" panel: whether it is open, on
 * which charge, which charges were new when it opened, and the mark that
 * opens it from the rows. The charges are
 * looked up by transaction id from one map, built when they change; rows the
 * charges do not name (other spaces', or older than the detector looked at)
 * get no mark.
 */
export function useRecurringChargesPanel(
    recurringCharges: ForecastRecurringCharges | undefined,
): RecurringChargesPanelState {
    const [open, setOpen] = useState(false);
    const [highlightedKey, setHighlightedKey] = useState<string | null>(null);
    const [requestedCharge, setRequestedCharge] =
        useState<RecurringChargesPanelState['requestedCharge']>(null);
    const newKeys = useNewOnOpen(open, recurringCharges);

    // Built from what the charges say, not from their identity: the table
    // rebuilds its columns (remounting every cell, closing a row's open menu)
    // when `markOf` changes, and the charges are a deferred prop that lands
    // after the rows, as a new object even when it changes no mark.
    const chargesKey = JSON.stringify(recurringCharges?.charges ?? []);
    const byTransactionId = useMemo(
        () =>
            chargesByTransactionId(
                JSON.parse(chargesKey) as ForecastRecurringCharge[],
            ),
        [chargesKey],
    );

    const openOn = useCallback((chargeKey: string) => {
        setHighlightedKey(chargeKey);
        setRequestedCharge(null);
        setOpen(true);
    }, []);

    const panel = useMemo<RecurringPanel>(
        () => ({
            chargeKeyOf: ({ id }) => byTransactionId.get(id)?.key ?? null,
            open: (key) => {
                openOn(key);
                setRequestedCharge({ key });
            },
        }),
        [byTransactionId, openOn],
    );

    const markOf = useCallback(
        (transaction: ServerTransaction) => {
            const charge = byTransactionId.get(transaction.id);

            return charge ? (
                <RecurringChargeMark
                    charge={charge}
                    onOpen={({ key }) => openOn(key)}
                />
            ) : null;
        },
        [byTransactionId, openOn],
    );

    return {
        open,
        onOpenChange: setOpen,
        highlightedKey,
        requestedCharge,
        newKeys,
        markOf,
        panel,
        headerButton: {
            unreviewedCount: recurringCharges?.unreviewedCount,
            onOpen: () => {
                setHighlightedKey(null);
                setRequestedCharge(null);
                setOpen(true);
            },
        },
    };
}
