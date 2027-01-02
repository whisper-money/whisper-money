import { frequencyLabel } from '@/components/transactions/recurring-charge-row';
import {
    linkConsequence,
    RecurringPickerBody,
    type RecurringPickerOption,
    RecurringPickerOverlay,
} from '@/components/transactions/recurring-picker';
import { AmountDisplay } from '@/components/ui/amount-display';
import { useLocale } from '@/hooks/use-locale';
import {
    type AnswerSuggestion,
    useRecurringChargeActions,
} from '@/hooks/use-recurring-charge-actions';
import { useRecurringChargeCandidates } from '@/hooks/use-recurring-link-candidates';
import { foldForSearch } from '@/lib/automation-rule-search';
import {
    type RecurringChargeCandidate,
    type RecurringChargeCandidates,
    type RecurringLinkMatch,
} from '@/types/forecast';
import { type ServerTransaction } from '@/types/transaction';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { useState } from 'react';

const NOTHING: RecurringChargeCandidates = {
    unavailable: null,
    concept: null,
    match: null,
    others: [],
};

/** Why there is no charge to pick, before any search. */
function emptyReason({
    unavailable,
    concept,
}: RecurringChargeCandidates): string {
    switch (unavailable) {
        case 'other_space':
            return __(
                'This transaction is in another space. Switch to it to add it to a recurring charge.',
            );
        case 'no_concept':
            return __(
                'This transaction’s description has no words to recognize it by, so it can’t be added to a recurring charge.',
            );
        case 'account_left_out':
            return __(
                'We only look for recurring charges in the accounts of your forecast, and this one isn’t among them.',
            );
        case 'out_of_history':
            return __(
                'We look for recurring charges in the payments of the last two years, and none of them has this description.',
            );
        case null:
            return concept?.charge
                ? __('This account has no other recurring charges.')
                : __(
                      'A recurring charge belongs to one account, and this one has none yet. They appear by themselves once a payment has repeated a few times.',
                  );
    }
}

interface PickerProps {
    transaction: ServerTransaction;
    onClose: () => void;
    /** Opens a charge, where the page has a panel for it. */
    viewCharge?: (key: string) => void;
    busy: boolean;
    accept: AnswerSuggestion;
}

/** Mounted while the picker is open, so each opening starts over. */
function PickerBody({
    transaction,
    onClose,
    viewCharge,
    busy,
    accept,
}: PickerProps) {
    const locale = useLocale();
    const [search, setSearch] = useState('');
    const [pickedKey, setPickedKey] = useState<string | null>(null);
    const { state, retry } = useRecurringChargeCandidates(transaction.id);
    const candidates = state.status === 'loaded' ? state.candidates : NOTHING;
    const { concept } = candidates;
    const needle = foldForSearch(search);
    const isFound = ({ name }: RecurringChargeCandidate) =>
        foldForSearch(name).includes(needle);
    const match =
        candidates.match && isFound(candidates.match) ? candidates.match : null;
    const others = candidates.others.filter(isFound);
    // Only what is on screen can be linked, and the match unless another is picked.
    const picked = others.find(({ key }) => key === pickedKey) ?? match;

    const optionOf = (
        charge: RecurringChargeCandidate & Partial<RecurringLinkMatch>,
    ): RecurringPickerOption => ({
        ...charge,
        id: charge.key,
        amount: -charge.amount,
        details: [
            frequencyLabel(charge.frequency),
            __('last on :date', {
                date: formatDate(charge.lastChargedOn, 'd MMM', locale),
            }),
        ].join(' · '),
    });

    return (
        <>
            {concept?.charge && (
                <p
                    className="px-6 pb-4 text-sm text-pretty"
                    data-test="recurring-link-current"
                >
                    {__(
                        'It is in the recurring charge “:name” now. If you pick another, it moves to that one.',
                        { name: concept.charge.name },
                    )}
                </p>
            )}
            <RecurringPickerBody
                status={state.status}
                onRetry={retry}
                loadError={__('Could not load the recurring charges.')}
                search={search}
                onSearchChange={setSearch}
                searchLabel={__('Search for a recurring charge')}
                listLabel={__('Recurring charge to add it to')}
                match={match && optionOf(match)}
                others={others.map(optionOf)}
                othersHeading={
                    match === null
                        ? __('Charges in this account')
                        : __('Other charges')
                }
                empty={
                    needle === ''
                        ? emptyReason(candidates)
                        : __('No recurring charge matches your search.')
                }
                nothingToPick={
                    state.status === 'loaded' &&
                    candidates.match === null &&
                    candidates.others.length === 0
                }
                picked={picked && optionOf(picked)}
                onPick={setPickedKey}
                consequence={
                    concept && picked ? linkConsequence(concept) : null
                }
                busy={busy}
                onLink={(onError) =>
                    concept &&
                    picked &&
                    accept(
                        {
                            chargeKey: picked.key,
                            chargeName: picked.name,
                            transactionId: concept.transactionId,
                            conceptName: concept.sourceText,
                            linkedBefore: concept.charge?.linkId
                                ? {
                                      name: concept.charge.name,
                                      linkId: concept.charge.linkId,
                                  }
                                : null,
                        },
                        viewCharge,
                        { onLinked: onClose, onError },
                    )
                }
            />
        </>
    );
}

/**
 * The button of the menu it was opened from, or of its row after a right
 * click. Looked for once it closes: linking draws the rows again. The edit
 * dialog's comes after the row's.
 */
function focusMenuOf(transactionId: string) {
    const menus = document.querySelectorAll<HTMLElement>(
        `[data-transaction-menu="${transactionId}"]`,
    );

    menus[menus.length - 1]?.focus();
}

/** Picks the recurring charge a transaction's description is added to. */
export function RecurringChargePicker({
    transaction,
    open,
    onClose,
    viewCharge,
}: {
    transaction: ServerTransaction | null;
    open: boolean;
    onClose: () => void;
    viewCharge?: (key: string) => void;
}) {
    const locale = useLocale();
    const { accept, busy } = useRecurringChargeActions();

    return (
        transaction && (
            <RecurringPickerOverlay
                open={open}
                onClose={onClose}
                busy={busy}
                title={__('Which charge is it from?')}
                description={
                    <>
                        {`${transaction.description} · ${formatDate(transaction.transaction_date, 'd MMM yyyy', locale)} · `}
                        <AmountDisplay
                            amountInCents={transaction.amount}
                            currencyCode={transaction.currency_code}
                        />
                    </>
                }
                returnFocus={() => focusMenuOf(transaction.id)}
            >
                <PickerBody
                    key={transaction.id}
                    transaction={transaction}
                    onClose={onClose}
                    viewCharge={viewCharge}
                    busy={busy}
                    accept={accept}
                />
            </RecurringPickerOverlay>
        )
    );
}
