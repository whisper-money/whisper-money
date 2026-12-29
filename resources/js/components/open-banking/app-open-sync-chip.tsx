import { AdaptivePopover } from '@/components/ui/adaptive-popover';
import { Spinner } from '@/components/ui/spinner';
import { useIsMobile } from '@/hooks/use-mobile';
import {
    areAllBanks,
    followAppOpenSync,
    hasFreshBalances,
    markSyncViewed,
    onlyNeedsReconnecting,
    takeSyncAnnouncement,
    useAppOpenSync,
    type SyncRound,
} from '@/lib/app-open-sync';
import { cn } from '@/lib/utils';
import { type SharedData } from '@/types';
import { formatMinutesAgo } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { usePage } from '@inertiajs/react';
import { CircleCheckIcon, CircleMinusIcon } from 'lucide-react';
import { useEffect, useState } from 'react';
import { AppOpenSyncPanel, panelTitle } from './app-open-sync-panel';

const MINUTE_MS = 60_000;

/** The chip's words: what stands out, and a quieter note after it. */
interface ChipText {
    text: string;
    note?: string;
}

/** The banks this round could not update, if any: neutral, not an error. */
function notUpdatedNote(round: SyncRound): string | undefined {
    const { banks } = round;
    const silent = banks.filter(({ state }) => state === 'no_answer').length;
    const broken = banks.filter(({ state }) => state === 'needs_user').length;

    if (silent > 0 && broken > 0) {
        return __(':count not updated', { count: silent + broken });
    }

    if (broken > 0) {
        return onlyNeedsReconnecting(round)
            ? __(':count to reconnect', { count: broken })
            : broken === 1
              ? __('1 connection to review')
              : __(':count connections to review', { count: broken });
    }

    return silent > 0
        ? __(':count without an answer', { count: silent })
        : undefined;
}

/** Whether any bank answered: without one there is no "updated" to claim. */
function isUpdated({ banks }: SyncRound): boolean {
    return banks.some(({ state }) => state === 'done');
}

function progressText({ banks }: SyncRound): ChipText {
    return {
        text: __('Updating (banks)'),
        note: __(':done of :total', {
            done: banks.filter(({ state }) => state !== 'waiting').length,
            total: banks.length,
        }),
    };
}

function resultText(round: SyncRound): ChipText {
    const { count } = round.transactions;
    const note = notUpdatedNote(round);

    if (count > 0) {
        return {
            text:
                count === 1
                    ? __('1 new (transactions)')
                    : __(':count new (transactions)', { count }),
            note,
        };
    }

    if (note === undefined) {
        return { text: __('All up to date') };
    }

    if (hasFreshBalances(round)) {
        return { text: __('Updated'), note };
    }

    // A balance moves on its own: not knowing it is not the same as no news.
    return isUpdated(round) || areAllBanks(round)
        ? { text: __('Nothing new'), note }
        : { text: __('Not updated'), note };
}

function minutesSince(time: string | null): number {
    return Math.floor((Date.now() - Date.parse(time ?? '')) / MINUTE_MS);
}

/** How long ago it was, once the result has been seen. */
function viewedText(round: SyncRound): ChipText {
    const minutes = minutesSince(round.finished_at);

    return {
        text:
            minutes >= 1
                ? __('Updated :time', { time: formatMinutesAgo(minutes) })
                : __('Updated just now'),
    };
}

/** The phone's version: one or two words. */
function compactText(
    round: SyncRound,
    full: ChipText,
    isQuiet: boolean,
): string {
    if (round.state === 'running') {
        return full.note ?? '';
    }

    if (notUpdatedNote(round) === undefined) {
        return isQuiet || round.transactions.count === 0
            ? __('Up to date')
            : full.text;
    }

    return isQuiet && isUpdated(round) ? __('Updated') : full.text;
}

/** What is left of it where not even that fits; nothing leaves the icon. */
function tightText(
    { state, banks, transactions }: SyncRound,
    hasNews: boolean,
): string | null {
    if (state === 'running') {
        const done = banks.filter((bank) => bank.state !== 'waiting').length;

        return `${done}/${banks.length}`;
    }

    return hasNews ? `+${Math.min(transactions.count, 99)}` : null;
}

/** Draws again every minute, for a text that says how long ago. */
function useMinuteTick(isEnabled: boolean): void {
    const [, setTicks] = useState(0);

    useEffect(() => {
        if (!isEnabled) {
            return;
        }

        const interval = setInterval(
            () => setTicks((ticks) => ticks + 1),
            MINUTE_MS,
        );

        return () => clearInterval(interval);
    }, [isEnabled]);
}

/**
 * How syncing the user's banks on opening the app is going, in the header, and
 * a panel with what it brought. Nothing at all for whoever has no round.
 */
export function AppOpenSyncChip() {
    const { auth } = usePage<SharedData>().props;
    const { round } = useAppOpenSync();
    const userId = auth.user.id;

    useEffect(() => followAppOpenSync(userId), [userId]);

    return round && <RoundChip round={round} />;
}

function RoundChip({ round }: { round: SyncRound }) {
    const { isViewed } = useAppOpenSync();
    const isMobile = useIsMobile();
    const [open, setOpen] = useState(false);
    const [announcement, setAnnouncement] = useState('');
    const isRunning = round.state === 'running';
    const isQuiet = isViewed && !open;
    const result = isRunning ? progressText(round) : resultText(round);
    const full = isQuiet && isUpdated(round) ? viewedText(round) : result;
    const sentence = [full.text, full.note].filter(Boolean).join(' · ');
    const hasNews = !isRunning && !isQuiet && round.transactions.count > 0;
    const compact = compactText(round, full, isQuiet);
    const tight = tightText(round, hasNews);
    const leftOut = isRunning ? undefined : notUpdatedNote(round);
    // What is read out starts with what is seen, and never leaves a bank out.
    const label = [
        isMobile && isQuiet && compact,
        sentence,
        full.note === undefined && leftOut,
    ]
        .filter(Boolean)
        .join(' · ');
    // The phone's header has room for the words or not depending on what else
    // is in it, so the chip goes by the space it is left.
    const [whereCompactFits, whereTightGoes] =
        compact.length <= 8
            ? ['@min-[104px]:inline', '@min-[104px]:hidden']
            : ['@min-[150px]:inline', '@min-[150px]:hidden'];
    // On the phone it may be all there is to see: no check for a partial round.
    const Icon =
        hasNews || leftOut === undefined ? CircleCheckIcon : CircleMinusIcon;

    useMinuteTick(isQuiet);

    useEffect(() => {
        if (open && !isRunning) {
            markSyncViewed();
        }
    }, [open, isRunning]);

    // The result only, once: not each step, nor again on the next page.
    useEffect(() => {
        if (!isRunning && takeSyncAnnouncement()) {
            setAnnouncement(sentence);
        }
    }, [isRunning, sentence]);

    return (
        <div
            className={
                isMobile
                    ? '@container flex min-w-0 flex-1 justify-end'
                    : 'contents'
            }
        >
            <span role="status" className="sr-only">
                {announcement}
            </span>
            <AdaptivePopover
                open={open}
                onOpenChange={setOpen}
                title={panelTitle(round)}
                trigger={
                    <button
                        type="button"
                        aria-label={`${label}. ${__('See details')}`}
                        className={cn(
                            // Taller to the thumb than to the eye, as the
                            // streak pill beside it.
                            'relative inline-flex h-[30px] min-w-[30px] shrink-0 cursor-pointer items-center justify-center gap-[7px] rounded-full border px-1.5 text-[13px] leading-none font-medium whitespace-nowrap tabular-nums transition-colors hover:bg-accent md:h-8 md:pr-3 md:pl-[9px] @min-[60px]:pr-3 @min-[60px]:pl-[9px]',
                            'after:absolute after:-inset-x-1 after:-inset-y-2 md:after:hidden',
                            // Narrower than itself, it would cover the logo.
                            '@max-[29px]:hidden',
                            isQuiet && 'border-transparent',
                            !isRunning && !hasNews && 'text-muted-foreground',
                        )}
                        data-testid="app-open-sync-chip"
                    >
                        {isRunning ? (
                            <Spinner
                                role={undefined}
                                aria-label={undefined}
                                aria-hidden
                                className="shrink-0 motion-reduce:animate-none"
                            />
                        ) : (
                            <Icon
                                aria-hidden
                                className={cn(
                                    'size-4 shrink-0',
                                    hasNews && 'text-success',
                                    // The figure takes its place: a green
                                    // check alone would say it by colour only.
                                    hasNews && isMobile && 'hidden',
                                    hasNews && isMobile && whereCompactFits,
                                )}
                            />
                        )}
                        {isMobile ? (
                            <>
                                <span
                                    className={cn('hidden', whereCompactFits)}
                                >
                                    {compact}
                                </span>
                                {tight && (
                                    <span
                                        className={cn(
                                            isRunning &&
                                                'hidden @min-[60px]:inline',
                                            whereTightGoes,
                                        )}
                                    >
                                        {tight}
                                    </span>
                                )}
                            </>
                        ) : (
                            <>
                                {full.text}
                                {full.note && (
                                    <span className="font-normal text-muted-foreground">
                                        {full.note}
                                    </span>
                                )}
                            </>
                        )}
                    </button>
                }
            >
                <AppOpenSyncPanel
                    round={round}
                    onNavigate={() => setOpen(false)}
                />
            </AdaptivePopover>
        </div>
    );
}
