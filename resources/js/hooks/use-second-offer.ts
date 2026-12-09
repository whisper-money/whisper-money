import { secondOfferDiscountFor } from '@/components/subscription/upgrade-dialog';
import { useOfferedPriceTier } from '@/hooks/use-price-tier';
import {
    manualCategorizationCount,
    onManualCategorization,
} from '@/lib/manual-categorization';
import { captureEvent } from '@/lib/posthog';
import { readOwnedValue, writeOwnedValue } from '@/lib/safe-storage';
import {
    backlog as backlogRoute,
    shown,
} from '@/routes/subscribe/second-offer';
import { type SecondOfferBacklog, type SharedData } from '@/types';
import { usePage } from '@inertiajs/react';
import axios from 'axios';
import { useEffect, useState } from 'react';

/**
 * How many transactions the user categorizes by hand in a browser session
 * before the offer appears: by then they have felt how slow it is.
 */
export const SECOND_OFFER_MANUAL_CATEGORIZATIONS = 5;

/**
 * Remembers, per user on this browser, that the offer was already shown. The
 * server stops offering it only once the "shown" stamp lands, and that POST
 * can be lost: offline, a session that died under the tab, a navigation that
 * cancels it. With this note, the next load that still gets the prop only
 * sends the stamp again. It holds per browser: another device, or a browser
 * that blocks storage, still relies on the stamp landing.
 */
const SHOWN_STORAGE_KEY = 'second-offer-shown';

/**
 * Once per page load at most, for a browser that blocks storage: leaving the
 * transactions list and coming back before the stamp lands remounts the page.
 */
let shownThisPageLoad = false;

export interface SecondOffer {
    /** The backlog the row argues with, once it is on screen; else null. */
    backlog: SecondOfferBacklog | null;
    dialogOpen: boolean;
    /** The row's call to action: opens the upgrade dialog. */
    openDialog: () => void;
    setDialogOpen: (open: boolean) => void;
    /** The row's close button: gone until the next time (there is none). */
    dismiss: () => void;
}

/**
 * The second Pro offer, as a row on the transactions list: for a user the
 * server says is eligible (`showSecondOffer`), once they have categorized
 * `SECOND_OFFER_MANUAL_CATEGORIZATIONS` transactions by hand in this session.
 * The backlog is read from the server at that moment, so its count already
 * reflects what they just sorted. Shown once: its first impression stamps it
 * on the server, which also starts the discount's window.
 */
export function useSecondOffer(): SecondOffer {
    const { showSecondOffer, auth, pricing } = usePage<SharedData>().props;
    const userId = auth.user.id;
    const tier = useOfferedPriceTier();
    const [categorized, setCategorized] = useState(manualCategorizationCount);
    // Kept as it was when the row appeared: the "shown" stamp makes the user
    // ineligible, and the row must not vanish or change its copy under them.
    const [backlog, setBacklog] = useState<SecondOfferBacklog | null>(null);
    const [dismissed, setDismissed] = useState(false);
    const [dialogOpen, setDialogOpen] = useState(false);

    useEffect(() => onManualCategorization(setCategorized), []);

    // Read once: the note this page writes when the row appears must not
    // turn it into an "already shown" one and resend the stamp.
    const [shownBefore] = useState(
        () => readOwnedValue(SHOWN_STORAGE_KEY, userId) !== null,
    );
    const alreadyShown = showSecondOffer && shownBefore;

    useEffect(() => {
        // Shown on this browser, but the server never heard: only resend the
        // stamp, without the row.
        if (alreadyShown) {
            void axios.post(shown.url()).catch(() => {});
        }
    }, [alreadyShown]);

    const isDue =
        showSecondOffer &&
        !alreadyShown &&
        categorized >= SECOND_OFFER_MANUAL_CATEGORIZATIONS;

    useEffect(() => {
        if (!isDue || shownThisPageLoad) {
            return;
        }

        shownThisPageLoad = true;

        axios
            .get<SecondOfferBacklog>(backlogRoute.url())
            .then(({ data }) => {
                // Nothing left to sort: no row, and the one chance is kept.
                if (data.count === 0) {
                    shownThisPageLoad = false;

                    return;
                }

                writeOwnedValue(
                    SHOWN_STORAGE_KEY,
                    userId,
                    new Date().toISOString(),
                );
                setBacklog(data);
                captureEvent('second_offer_shown', eventProperties(data));
                // Nothing to do with the answer: if it never lands, the next
                // page load that still gets the prop sends it again.
                void axios.post(shown.url()).catch(() => {});
            })
            .catch(() => {
                shownThisPageLoad = false;
            });
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [isDue, userId]);

    function eventProperties(
        shownBacklog: SecondOfferBacklog,
    ): Record<string, unknown> {
        return {
            placement: 'transactions_row',
            trigger: 'manual_categorization',
            uncategorized_count: shownBacklog.count,
            price_tier: tier,
            discount_percent:
                secondOfferDiscountFor(pricing, tier)?.percentOff ?? null,
        };
    }

    return {
        backlog: dismissed ? null : backlog,
        dialogOpen,
        openDialog: () => {
            if (backlog !== null) {
                captureEvent('second_offer_clicked', eventProperties(backlog));
            }
            setDialogOpen(true);
        },
        setDialogOpen,
        dismiss: () => {
            if (backlog !== null) {
                captureEvent(
                    'second_offer_dismissed',
                    eventProperties(backlog),
                );
            }
            setDismissed(true);
        },
    };
}
