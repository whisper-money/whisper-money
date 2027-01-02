import { store as linkConcept } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringLinkController';
import { type RunRecurringAction } from '@/components/transactions/recurring-charge-row';
import {
    linkConsequence,
    RecurringPickerBody,
    type RecurringPickerOption,
    RecurringPickerOverlay,
} from '@/components/transactions/recurring-picker';
import { useLocale } from '@/hooks/use-locale';
import { useRecurringLinkCandidates } from '@/hooks/use-recurring-link-candidates';
import {
    type ForecastRecurringCharge,
    type RecurringLinkCandidate,
    type RecurringLinkMatch,
} from '@/types/forecast';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { type RefObject, useState } from 'react';
import { toast } from 'sonner';

interface PickerProps {
    charge: ForecastRecurringCharge;
    busy: boolean;
    run: RunRecurringAction;
    onClose: () => void;
}

/** Mounted while the picker is open, so each opening starts over. */
function PickerBody({ charge, busy, run, onClose }: PickerProps) {
    const locale = useLocale();
    const [search, setSearch] = useState('');
    const [pickedId, setPickedId] = useState<string | null>(null);
    const { state, retry } = useRecurringLinkCandidates(
        charge.key,
        search.trim(),
    );
    const { match, others } =
        state.status === 'loaded'
            ? state.candidates
            : { match: null, others: [] };
    const searched = state.status === 'loaded' && state.search !== '';
    // Only what is on screen can be linked, and the match unless another is picked.
    const picked =
        others.find((candidate) => candidate.id === pickedId) ?? match;

    const optionOf = (
        candidate: RecurringLinkCandidate & Partial<RecurringLinkMatch>,
    ): RecurringPickerOption => ({
        ...candidate,
        details: [
            formatDate(candidate.date, 'd MMM yyyy', locale),
            charge.accountName,
            candidate.description !== candidate.name && candidate.description,
            candidate.chargeName !== null &&
                __('In “:name”', { name: candidate.chargeName }),
        ]
            .filter(Boolean)
            .join(' · '),
    });

    const link = (showError: (message: string) => void) =>
        picked !== null &&
        run(
            linkConcept(),
            { key: charge.key, transaction_id: picked.id },
            () => {
                onClose();
                toast.success(
                    __('“:name” is now part of this recurring charge.', {
                        name: picked.name,
                    }),
                );
            },
            showError,
        );

    return (
        <RecurringPickerBody
            status={state.status}
            onRetry={retry}
            loadError={__('Could not load the transactions.')}
            search={search}
            onSearchChange={setSearch}
            searchLabel={__('Search for a transaction')}
            listLabel={__('Transaction to add')}
            match={match && optionOf(match)}
            others={others.map(optionOf)}
            othersHeading={
                searched
                    ? __('Results')
                    : match === null
                      ? __('Recent transactions')
                      : __('Other recent transactions')
            }
            empty={
                searched
                    ? __('No payment in this account matches your search.')
                    : __('This account has no other payments to add.')
            }
            picked={picked && optionOf(picked)}
            onPick={setPickedId}
            consequence={
                picked &&
                [
                    linkConsequence(picked),
                    picked.chargeName !== null &&
                        __(
                            'It will move here from the recurring charge “:name”.',
                            { name: picked.chargeName },
                        ),
                ]
                    .filter(Boolean)
                    .join(' ')
            }
            busy={busy}
            onLink={link}
        />
    );
}

/**
 * Picks a transaction whose description is added to a recurring charge, over
 * the charge's detail.
 */
export function RecurringChargeLinkPicker({
    open,
    opener,
    ...props
}: PickerProps & {
    open: boolean;
    /** The button that opens it, which takes the focus back. */
    opener: RefObject<HTMLButtonElement | null>;
}) {
    return (
        <RecurringPickerOverlay
            open={open}
            onClose={props.onClose}
            busy={props.busy}
            title={__('Add a transaction')}
            description={__('To :name', { name: props.charge.name })}
            returnFocus={() => opener.current?.focus()}
        >
            <PickerBody {...props} />
        </RecurringPickerOverlay>
    );
}
