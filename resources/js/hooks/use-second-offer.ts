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
 * How many uncategorized transactions the user categorizes by hand in a
 * browser session before the offer appears: by then they have felt how slow
 * it is.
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

/** The offer while its row is on screen. */
export interface SecondOffer {
    /** What the row argues with, as it was when the row appeared. */
    backlog: SecondOfferBacklog;
    /** The row's first paint: stamps it as shown and tracks it. */
    recordImpression: () => void;
    dialogOpen: boolean;
    /** The row's call to action: opens the upgrade dialog. */
    openDialog: () => void;
    setDialogOpen: (open: boolean) => void;
    /** The row's close button: gone, and not offered again. */
    dismiss: () => void;
}

/**
 * The second Pro offer, as a row on the transactions list: for a user the
 * server says is eligible (`showSecondOffer`), once they have categorized
 * `SECOND_OFFER_MANUAL_CATEGORIZATIONS` transactions by hand in this session.
 * The backlog is read from the server at that moment, so its count already
 * reflects what they just sorted. Shown once: the row's first paint stamps it
 * on the server, which also starts the discount's window. It stays until it
 * is dismissed or the page is left. Null while there is no row to draw.
 */
export function useSecondOffer(): SecondOffer | null {
    const { showSecondOffer, auth, pricing } = usePage<SharedData>().props;
    const userId = auth.user.id;
    const tier = useOfferedPriceTier();
    const [categorized, setCategorized] = useState(() =>
        manualCategorizationCount(userId),
    );
    // Kept as it was when the row appeared: the "shown" stamp makes the user
    // ineligible, and the row must not vanish or change its copy under them.
    const [backlog, setBacklog] = useState<SecondOfferBacklog | null>(null);
    const [dismissed, setDismissed] = useState(false);
    const [dialogOpen, setDialogOpen] = useState(false);
    // Read once: the note the row writes when it appears must not turn it
    // into an "already shown" one and resend the stamp.
    const [shownBefore] = useState(
        () =>
            shownThisPageLoad ||
            readOwnedValue(SHOWN_STORAGE_KEY, userId) !== null,
    );

    useEffect(() => onManualCategorization(setCategorized), []);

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
        !shownBefore &&
        categorized >= SECOND_OFFER_MANUAL_CATEGORIZATIONS;

    useEffect(() => {
        if (!isDue) {
            return;
        }

        // Left before the answer came: nothing was shown, so nothing is
        // spent. A backlog of zero leaves no row and keeps the one chance.
        const controller = new AbortController();

        axios
            .get<SecondOfferBacklog>(backlogRoute.url(), {
                signal: controller.signal,
            })
            .then(({ data }) => {
                if (data.count > 0) {
                    setBacklog(data);
                }
            })
            .catch(() => {});

        return () => controller.abort();
    }, [isDue]);

    if (backlog === null || dismissed) {
        return null;
    }

    const eventProperties = {
        placement: 'transactions_row',
        trigger: 'manual_categorization',
        uncategorized_count: backlog.count,
        price_tier: tier,
        discount_percent:
            secondOfferDiscountFor(pricing, tier)?.percentOff ?? null,
    };

    return {
        backlog,
        recordImpression: () => {
            if (shownThisPageLoad) {
                return;
            }

            shownThisPageLoad = true;
            writeOwnedValue(
                SHOWN_STORAGE_KEY,
                userId,
                new Date().toISOString(),
            );
            captureEvent('second_offer_shown', eventProperties);
            // Nothing to do with the answer: if it never lands, the next page
            // load that still gets the prop sends it again.
            void axios.post(shown.url()).catch(() => {});
        },
        dialogOpen,
        openDialog: () => {
            captureEvent('second_offer_clicked', eventProperties);
            setDialogOpen(true);
        },
        setDialogOpen,
        dismiss: () => {
            captureEvent('second_offer_dismissed', eventProperties);
            setDismissed(true);
        },
    };
}
