import { MedalProgress } from '@/components/achievements/achievement-cell';
import { monthsLabel } from '@/components/achievements/achievement-figure';
import { useChallengesToast } from '@/components/achievements/use-challenges-toast';
import { NOTICE_TOASTER_ID } from '@/components/app-toaster';
import { categorizeHref } from '@/lib/categorize-href';
import { onCategorized } from '@/lib/manual-categorization';
import { shortcutRegistry } from '@/lib/shortcut-registry';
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
 *
 * Never over an open modal: it would cover the dialog's own buttons with a link
 * that leaves the page. It waits there, which is not an answer.
 */
const TOAST_ID = 'uncategorized-transactions';

/** Long enough to answer a run of quick edits with one request. */
const REFRESH_DELAY_MS = 400;

/**
 * How long after the last modal starts closing the prompt comes back: past the
 * slowest close animation (vaul's 500ms), so it neither covers a dialog on its
 * way out nor lands under the second tap of a double tap on "Save".
 */
const RETURN_DELAY_MS = 500;

type Prompt = NonNullable<Challenges['uncategorized']>;

let shown = false;

/** What the toast says while it is up; `shown` stays set once it is gone. */
let current: Prompt | null = null;

/** From a modal opening until the prompt is back from under it. */
let isCovered = false;

/** Set from the last modal starting to close until the prompt may come back. */
let returnTimer: number | undefined;

let refreshTimer: number | undefined;
let cancelRefresh: (() => void) | undefined;

/** Asked and not answered yet: leaving the page cancels the request. */
let isAnswerOwed = false;

function stopRefreshing(): void {
    window.clearTimeout(refreshTimer);
    cancelRefresh?.();
    cancelRefresh = undefined;
}

function close(): void {
    current = null;
    isAnswerOwed = false;
    stopRefreshing();
    toast.dismiss(TOAST_ID);
}

/**
 * Puts the current prompt on screen, or updates it there. Under a modal it is
 * hidden rather than dismissed: it keeps following what is pending, and the page
 * behind keeps the room it had at its end, and so its scroll.
 */
function publish(): void {
    if (current === null) {
        return;
    }

    const prompt = current;
    const isModalOpen = shortcutRegistry.isModalOpen();

    // The other toasts take the room back while the modal is open, and leave it
    // as soon as it starts closing: the one that tells how the save went then
    // rests in one place, instead of sliding from under a finger.
    document.documentElement.toggleAttribute(
        'data-notice-under-modal',
        isModalOpen,
    );

    toast.custom(() => <UncategorizedToastBody prompt={prompt} />, {
        id: TOAST_ID,
        toasterId: NOTICE_TOASTER_ID,
        duration: Infinity,
        dismissible: false,
        // On sonner's own element, which takes focus even when it is empty.
        style: isCovered || isModalOpen ? { display: 'none' } : undefined,
    });
}

/**
 * Publishes, and brings the prompt back from under a modal once that is out of
 * the way and no answer is owed: back earlier, it would show the count from
 * before the save, or show up only to go away.
 */
function settle(): void {
    if (returnTimer === undefined && !isAnswerOwed) {
        isCovered = false;
    }

    publish();
}

function followModals(isOpen: boolean): void {
    window.clearTimeout(returnTimer);
    returnTimer = isOpen
        ? undefined
        : window.setTimeout(() => {
              returnTimer = undefined;
              settle();
          }, RETURN_DELAY_MS);
    isCovered = true;
    publish();
}

/**
 * Asks the server what is left, for a toast that is up. Only its answer changes
 * the toast: a page that was prefetched, or that comes from history or from the
 * offline cache, may carry a count from before the last change.
 */
function refresh(): void {
    if (current === null) {
        return;
    }

    stopRefreshing();
    isAnswerOwed = true;

    // Nobody is waiting for it: the next change or visit asks again.
    const giveUpQuietly = () => {
        isAnswerOwed = false;
        settle();

        return false;
    };

    refreshTimer = window.setTimeout(() => {
        router.reload({
            only: ['challenges'],
            onCancelToken: ({ cancel }) => {
                cancelRefresh = cancel;
            },
            onSuccess: ({ props }) => {
                const { challenges } = props as unknown as SharedData;

                cancelRefresh = undefined;
                isAnswerOwed = false;

                // No challenges at all (the subscription screens) says nothing
                // about what is pending.
                if (current === null || !challenges) {
                    settle();

                    return;
                }

                if (challenges.uncategorized === null) {
                    close();

                    return;
                }

                current = challenges.uncategorized;
                settle();
            },
            onHttpException: giveUpQuietly,
            onNetworkError: giveUpQuietly,
        });
    }, REFRESH_DELAY_MS);
}

/**
 * Has a toast that is up ask again after every categorization, when a response
 * disagrees with it, and when the page changes under a request or comes from
 * history, which brings no response. Also keeps it out of the way of modals.
 */
function followPending(): () => void {
    const stops = [
        onCategorized(refresh),
        shortcutRegistry.onModalOpenChange(followModals),
        router.on('success', ({ detail }) => {
            const { challenges } = detail.page.props as unknown as SharedData;

            if (
                !isAnswerOwed &&
                challenges &&
                challenges.uncategorized?.count !== current?.count
            ) {
                refresh();
            }
        }),
        router.on('navigate', ({ detail }) => {
            if (isAnswerOwed || detail.type === 'history') {
                refresh();
            }
        }),
    ];

    return () => stops.forEach((stop) => stop());
}

/** The gap sonner leaves between two toasts. */
const TOAST_GAP_PX = 14;

/**
 * Says how much room the notice takes, for the other toasts to stack above it
 * (`app-toaster.tsx`) and the page to scroll clear of it
 * (`app-sidebar-layout.tsx`). Hidden, it keeps the last one: losing it would
 * move the scroll of the page behind a dialog.
 */
function publishRoom(notice: HTMLDivElement): () => void {
    const { style } = document.documentElement;
    const observer = new ResizeObserver(() => {
        if (notice.offsetHeight > 0) {
            style.setProperty(
                '--notice-room',
                `${notice.offsetHeight + TOAST_GAP_PX}px`,
            );
        }
    });
    observer.observe(notice);

    return () => {
        observer.disconnect();
        style.removeProperty('--notice-room');
    };
}

function UncategorizedToastBody({ prompt }: { prompt: Prompt }) {
    const progress = prompt.medal?.progress ?? null;

    return (
        <div
            ref={publishRoom}
            className="flex w-full gap-3 rounded-lg border bg-popover p-3.5 text-popover-foreground shadow-lg"
        >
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

    current = challenges.uncategorized;

    // Published a tick late, on purpose. Sonner hands a new toast straight to
    // whoever is subscribed and keeps no backlog, and `<Toaster/>` subscribes
    // from an effect of its own — so a toast raised while the shell is still
    // mounting is broadcast to nobody and lost, silently and for good, because
    // the latch above has already been thrown. Sibling effects flush in the
    // order the components appear, which would make this work or not depending
    // on where in `app.tsx` this one sits; a microtask runs after the whole
    // flush instead, so the position stops mattering.
    queueMicrotask(publish);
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
