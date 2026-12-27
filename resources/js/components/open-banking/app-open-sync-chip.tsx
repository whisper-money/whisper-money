import { AdaptivePopover } from '@/components/ui/adaptive-popover';
import { Spinner } from '@/components/ui/spinner';
import { useIsMobile } from '@/hooks/use-mobile';
import {
    followAppOpenSync,
    markSyncViewed,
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
import { AppOpenSyncPanel } from './app-open-sync-panel';

const MINUTE_MS = 60_000;

/** The chip's words: what stands out, and a quieter note after it. */
interface ChipText {
    text: string;
    note?: string;
}

/** The banks this round could not update, if any: neutral, not an error. */
function notUpdatedNote({ banks }: SyncRound): string | undefined {
    const silent = banks.filter(({ state }) => state === 'no_answer').length;
    const broken = banks.filter(({ state }) => state === 'needs_user').length;

    if (silent > 0 && broken > 0) {
        return __(':count not updated', { count: silent + broken });
    }

    if (broken > 0) {
        return __(':count to reconnect', { count: broken });
    }

    return silent > 0
        ? __(':count without an answer', { count: silent })
        : undefined;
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

    return note === undefined
        ? { text: __('All up to date') }
        : { text: __('Nothing new'), note };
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
function compactText(round: SyncRound, full: ChipText, isQuiet: boolean) {
    if (round.state === 'running') {
        return full.note;
    }

    if (notUpdatedNote(round) === undefined) {
        return isQuiet || round.transactions.count === 0
            ? __('Up to date')
            : full.text;
    }

    return isQuiet ? __('Updated') : full.text;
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
    const isUpdated = round.banks.some(({ state }) => state === 'done');
    // A round no bank answered has no "updated" to turn quiet into.
    const isQuiet = isViewed && !open;
    const result = isRunning ? progressText(round) : resultText(round);
    const full = isQuiet && isUpdated ? viewedText(round) : result;
    const sentence = [full.text, full.note].filter(Boolean).join(' · ');
    const hasNews = !isRunning && !isQuiet && round.transactions.count > 0;
    const Icon = isUpdated ? CircleCheckIcon : CircleMinusIcon;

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
        <>
            <span role="status" className="sr-only">
                {announcement}
            </span>
            <AdaptivePopover
                open={open}
                onOpenChange={setOpen}
                title={__('Updating your banks')}
                trigger={
                    <button
                        type="button"
                        aria-label={`${sentence}. ${__('See details')}`}
                        className={cn(
                            // Taller to the thumb than to the eye, as the
                            // streak pill beside it.
                            'relative inline-flex h-[30px] shrink-0 cursor-pointer items-center gap-[7px] rounded-full border pr-3 pl-[9px] text-[13px] leading-none font-medium whitespace-nowrap tabular-nums transition-colors hover:bg-accent md:h-8',
                            'after:absolute after:inset-x-0 after:-inset-y-2 md:after:hidden',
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
                                className="motion-reduce:animate-none"
                            />
                        ) : (
                            <Icon
                                aria-hidden
                                className={cn(
                                    'size-4',
                                    hasNews && 'text-success',
                                )}
                            />
                        )}
                        {isMobile ? (
                            compactText(round, full, isQuiet)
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
        </>
    );
}
