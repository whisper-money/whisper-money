import { update as moveKind } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringKindController';
import {
    store as linkConcept,
    destroy as unlinkConcept,
} from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringLinkController';
import { store as rejectConcept } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringRejectionController';
import {
    type DismissRecurringCharge,
    type RunRecurringAction,
    type UnlinkRecurringConcept,
} from '@/components/transactions/recurring-charge-row';
import { fetchRecurringChargeHistory } from '@/hooks/use-recurring-charge-history';
import { type RecurringChargeSuggestion } from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import { useState } from 'react';
import { toast } from 'sonner';

/** A charge and a transaction whose concept is, or isn't, the charge's. */
export type RecurringPair = Pick<
    RecurringChargeSuggestion,
    'chargeKey' | 'chargeName' | 'transactionId' | 'conceptName'
> & {
    /** The charge it was linked to until now, where undoing puts it back. */
    linkedBefore?: { key: string; name: string } | null;
};

export type AnswerSuggestion = (
    pair: RecurringPair,
    /** Opens the charge, where there is a panel for it. */
    viewCharge?: (key: string) => void,
    picker?: {
        onLinked: () => void;
        /** Shows the server's message, in place of a toast. */
        onError: (message: string) => void;
    },
) => void;

/**
 * Says what was done, with a way back and, with `view`, one to the charge. The
 * open panel leaves the page without pointer events: the toast takes them back,
 * so its buttons can be clicked.
 */
function toastWithUndo(
    message: string,
    undo: (() => void) | null,
    view?: () => void,
) {
    toast.success(message, {
        closeButton: true,
        duration: 10000,
        className: 'pointer-events-auto',
        action:
            undo === null ? undefined : { label: __('Undo'), onClick: undo },
        cancel:
            view === undefined
                ? undefined
                : { label: __('View charge'), onClick: view },
    });
}

export interface RecurringChargeActions {
    run: RunRecurringAction;
    dismiss: DismissRecurringCharge;
    unlink: UnlinkRecurringConcept;
    accept: AnswerSuggestion;
    reject: AnswerSuggestion;
    busy: boolean;
}

/**
 * What can be done to a charge: the request redirects back to the page, which
 * answers with the charges alone (or with nothing, where there is no panel), so
 * the panel and the header's count move together while the rows stay as they are.
 * Dismissing one as not recurring says so in a toast that can undo it,
 * putting back the kind it had, and so do taking a concept out of it and
 * answering whether a new concept is the same charge.
 */
export function useRecurringChargeActions(): RecurringChargeActions {
    const [busy, setBusy] = useState(false);

    const run: RunRecurringAction = (route, data = {}, onSuccess, onError) =>
        router.visit(route.url, {
            method: route.method,
            data,
            only: ['recurringCharges'],
            preserveScroll: true,
            preserveState: true,
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
            onSuccess,
            onError: (errors) => {
                (onError ?? toast.error)(
                    Object.values(errors)[0] ??
                        __('The change could not be saved.'),
                );
            },
        });

    const dismiss: DismissRecurringCharge = (charge) =>
        run(moveKind(), { key: charge.key, kind: 'not_recurring' }, () =>
            toastWithUndo(
                __(':name is no longer listed as a recurring charge.', {
                    name: charge.name,
                }),
                () => run(moveKind(), { key: charge.key, kind: charge.kind }),
            ),
        );

    const unlink: UnlinkRecurringConcept = (charge, link, transactionId) =>
        run(unlinkConcept(link.id), {}, () =>
            toastWithUndo(
                __('“:name” is no longer part of this recurring charge.', {
                    name: link.name,
                }),
                transactionId === null
                    ? null
                    : () =>
                          run(linkConcept(), {
                              key: charge.key,
                              transaction_id: transactionId,
                          }),
            ),
        );

    /** The charge's history is what names the link that accepting made. */
    const undoAccept = async (pair: RecurringPair) => {
        const { chargeKey, transactionId, conceptName } = pair;
        // Another answer sent meanwhile would be cut short by the unlinking.
        setBusy(true);
        const linkId = await fetchRecurringChargeHistory(chargeKey)
            .then(
                ({ transactions }) =>
                    transactions.find(({ id }) => id === transactionId)?.linkId,
            )
            .catch(() => null);

        if (linkId) {
            unlink(
                { key: chargeKey },
                { id: linkId, name: conceptName },
                transactionId,
            );
        } else {
            setBusy(false);
            toast.error(__('The change could not be saved.'));
        }
    };

    const answerOf = (pair: RecurringPair) => ({
        key: pair.chargeKey,
        transaction_id: pair.transactionId,
    });

    const accept: AnswerSuggestion = (pair, viewCharge, picker) =>
        run(
            linkConcept(),
            answerOf(pair),
            () => {
                const { linkedBefore, ...linked } = pair;
                picker?.onLinked();
                toastWithUndo(
                    __('“:name” is now part of “:charge”.', {
                        name: pair.conceptName,
                        charge: pair.chargeName,
                    }),
                    linkedBefore
                        ? () =>
                              accept(
                                  {
                                      ...linked,
                                      chargeKey: linkedBefore.key,
                                      chargeName: linkedBefore.name,
                                      linkedBefore: {
                                          key: pair.chargeKey,
                                          name: pair.chargeName,
                                      },
                                  },
                                  viewCharge,
                              )
                        : () => void undoAccept(pair),
                    viewCharge && (() => viewCharge(pair.chargeKey)),
                );
            },
            picker?.onError,
        );

    // Linking them replaces the rejection, so a wrong "Not the same" has a way back.
    const reject: AnswerSuggestion = (pair, viewCharge) =>
        run(rejectConcept(), answerOf(pair), () =>
            toastWithUndo(
                __(
                    '“:name” is not part of “:charge”. We won’t ask you about these two again.',
                    {
                        name: pair.conceptName,
                        charge: pair.chargeName,
                    },
                ),
                () => accept(pair, viewCharge),
            ),
        );

    return { run, dismiss, unlink, accept, reject, busy };
}
