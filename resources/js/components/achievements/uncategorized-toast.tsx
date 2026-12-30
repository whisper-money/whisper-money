import { MedalProgress } from '@/components/achievements/achievement-cell';
import { monthsLabel } from '@/components/achievements/achievement-figure';
import { useChallengesToast } from '@/components/achievements/use-challenges-toast';
import { categorizeHref } from '@/lib/categorize-href';
import { onCategorized } from '@/lib/manual-categorization';
import { snooze } from '@/routes/achievements/uncategorized';
import { type Challenges, type SharedData } from '@/types';
import { __ } from '@/utils/i18n';
import { Link, router } from '@inertiajs/react';
import axios from 'axios';
import { TagsIcon } from 'lucide-react';
import { useEffect } from 'react';
import { toast } from 'sonner';

/**
 * "You have transactions with no category" — the one nudge that asks for work
 * rather than announcing something.
 *
 * Persistent on purpose: no timer, no close button, no swipe. It goes away by
 * being acted on, by the server having nothing left to ask for, or by being put
 * away for three days, and putting it away is recorded on the user so the phone
 * honours what was said on the laptop.
 *
 * One per session. It is fired from the shell rather than from a page, so
 * without the guard every navigation would stack another copy of the same ask.
 */
const TOAST_ID = 'uncategorized-transactions';

/** Long enough to answer a run of quick edits with one request. */
const REFRESH_DELAY_MS = 400;

type Prompt = NonNullable<Challenges['uncategorized']>;

let shown = false;

/** Whether the toast is up right now; `shown` stays set once it is gone. */
let isOpen = false;

let refreshTimer: number | undefined;
let cancelRefresh: (() => void) | null = null;

function stopRefreshing(): void {
    window.clearTimeout(refreshTimer);
    cancelRefresh?.();
    cancelRefresh = null;
}

function close(): void {
    isOpen = false;
    stopRefreshing();
    toast.dismiss(TOAST_ID);
}

function publish(prompt: Prompt): void {
    toast.custom(() => <UncategorizedToastBody prompt={prompt} />, {
        id: TOAST_ID,
        duration: Infinity,
        dismissible: false,
    });
}

/**
 * Asks the server what is left, for a toast that is up. Its answer is the only
 * one that closes the toast: the props of a page from the offline cache or from
 * history may be from before the transactions arrived.
 */
function refresh(): void {
    if (!isOpen) {
        return;
    }

    stopRefreshing();
    refreshTimer = window.setTimeout(() => {
        router.reload({
            only: ['challenges'],
            onCancelToken: ({ cancel }) => {
                cancelRefresh = cancel;
            },
            onSuccess: ({ props }) => {
                cancelRefresh = null;

                const { challenges } = props as unknown as SharedData;

                // No challenges at all (the subscription screens) says nothing
                // about what is pending.
                if (isOpen && challenges?.uncategorized === null) {
                    close();
                }
            },
            // Nobody is waiting for this: the next change or visit asks again.
            onHttpException: () => false,
            onNetworkError: () => false,
            onFinish: () => {
                cancelRefresh = null;
            },
        });
    }, REFRESH_DELAY_MS);
}

/**
 * Keeps a toast that is up in step with the server: after every categorization,
 * and with what each response brings. `success` rather than `navigate`, which
 * a page drawn from the offline cache fires before its fresh props land.
 */
function followPending(): () => void {
    const stops = [
        onCategorized(refresh),
        router.on('success', ({ detail }) => {
            const { challenges } = detail.page.props as unknown as SharedData;

            if (!isOpen || !challenges) {
                return;
            }

            if (challenges.uncategorized) {
                publish(challenges.uncategorized);
            } else if (cancelRefresh === null) {
                // Not while asking already: this may be that very answer.
                refresh();
            }
        }),
        router.on('navigate', ({ detail }) => {
            // An answer for the page just left would be read from this one's
            // props, and going back brings no response at all.
            if (cancelRefresh !== null || detail.type === 'history') {
                refresh();
            }
        }),
    ];

    return () => stops.forEach((stop) => stop());
}

function UncategorizedToastBody({ prompt }: { prompt: Prompt }) {
    const progress = prompt.medal?.progress ?? null;

    return (
        <div className="flex w-full gap-3 rounded-lg border bg-popover p-3.5 text-popover-foreground shadow-lg">
            <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted">
                <TagsIcon className="size-[17px]" />
            </span>

            <div className="flex min-w-0 flex-1 flex-col gap-1">
                <span className="text-[13px] leading-4 font-medium">
                    {__(':count uncategorized transactions', {
                        count: prompt.count,
                    })}
                </span>
                <span className="text-[13px] leading-[17px] text-pretty text-muted-foreground">
                    {__(
                        'A month with everything categorized is a month you can actually read.',
                    )}
                </span>

                {progress && (
                    <MedalProgress
                        progress={progress}
                        goalLabel={monthsLabel(progress.goal)}
                        className="mt-0.5"
                    />
                )}

                <div className="mt-2 flex items-center gap-2">
                    <Link
                        href={categorizeHref({ monthInProgress: true })}
                        onClick={close}
                        className="inline-flex h-[26px] items-center rounded-md bg-primary px-2.5 text-xs font-medium text-primary-foreground transition-opacity hover:opacity-90"
                    >
                        {__('Categorize')}
                    </Link>
                    <button
                        type="button"
                        onClick={() => {
                            close();
                            // Nothing to do with the answer, and nothing to
                            // show if it never lands: the toast is already gone
                            // and the next page load asks again.
                            void axios.post(snooze.url()).catch(() => {});
                        }}
                        className="inline-flex h-[26px] cursor-pointer items-center rounded-md px-2 text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
                    >
                        {__('Not now')}
                    </button>
                </div>
            </div>
        </div>
    );
}

function show(challenges: Challenges | null | undefined): void {
    if (shown || !challenges?.uncategorized) {
        return;
    }

    shown = true;
    isOpen = true;

    const prompt = challenges.uncategorized;

    // Published a tick late, on purpose. Sonner hands a new toast straight to
    // whoever is subscribed and keeps no backlog, and `<Toaster/>` subscribes
    // from an effect of its own — so a toast raised while the shell is still
    // mounting is broadcast to nobody and lost, silently and for good, because
    // the latch above has already been thrown. Sibling effects flush in the
    // order the components appear, which would make this work or not depending
    // on where in `app.tsx` this one sits; a microtask runs after the whole
    // flush instead, so the position stops mattering.
    queueMicrotask(() => publish(prompt));
}

/**
 * Mounted once in the shell, beside the toaster. Fires on the first page that
 * carries the prompt — the props are lazy, so the very first render of a hard
 * reload already has them — and re-checks on navigation for the reader whose
 * first screen had nothing to categorize. Once up, it follows what is pending.
 */
export function UncategorizedToast({
    initialChallenges,
}: {
    initialChallenges: Challenges | null;
}) {
    useChallengesToast(initialChallenges, show);
    useEffect(followPending, []);

    return null;
}
