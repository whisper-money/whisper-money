import { useLocale } from '@/hooks/use-locale';
import { useOfflineStatus } from '@/hooks/use-offline-status';
import { __ } from '@/utils/i18n';
import { RefreshCw, WifiOff, type LucideIcon } from 'lucide-react';
import { useEffect, useState, type ReactNode } from 'react';

/**
 * How long a cached page may take to refresh before we say so. Most refreshes
 * land well within it, and a strip that flashes on every visit is worse than
 * none.
 */
const UPDATING_DELAY_MS = 2_000;

const AGE_TICK_MS = 30_000;

const MINUTE_MS = 60_000;

/**
 * Says, on every app page, that the data on screen may be old: because there
 * is no connection, or because its refresh is taking a while. Nothing at all
 * when online and fresh.
 */
export function OfflineBanner() {
    const { isOnline, cachedAt } = useOfflineStatus();

    return (
        <>
            {/* Announced on its own: the visible age changes every minute. */}
            <span role="status" className="sr-only">
                {!isOnline && __('Offline')}
            </span>
            {!isOnline && (
                <Strip icon={WifiOff}>
                    {cachedAt === null ? (
                        __('Offline')
                    ) : (
                        <DataAge
                            cachedAt={cachedAt}
                            justNow={__('Offline · data just updated')}
                            older="Offline · data from :time"
                        />
                    )}
                </Strip>
            )}
            {isOnline && cachedAt !== null && (
                <UpdatingStrip cachedAt={cachedAt} />
            )}
        </>
    );
}

function UpdatingStrip({ cachedAt }: { cachedAt: number }) {
    const [isSlow, setIsSlow] = useState(false);

    useEffect(() => {
        const timeout = setTimeout(() => setIsSlow(true), UPDATING_DELAY_MS);

        return () => clearTimeout(timeout);
    }, []);

    if (!isSlow) {
        return null;
    }

    return (
        <Strip icon={RefreshCw}>
            <DataAge
                cachedAt={cachedAt}
                justNow={__('Updating...')}
                older="Updating · data from :time"
            />
        </Strip>
    );
}

function Strip({
    icon: Icon,
    children,
}: {
    icon: LucideIcon;
    children: ReactNode;
}) {
    return (
        <div
            className="flex items-center justify-center gap-2 bg-muted px-5 py-2 text-sm text-muted-foreground"
            data-testid="offline-banner"
        >
            <Icon className="size-4 shrink-0" aria-hidden />
            <span>{children}</span>
        </div>
    );
}

/** The sentence with how long ago the data was cached, kept current while open. */
function DataAge({
    cachedAt,
    justNow,
    older,
}: {
    cachedAt: number;
    justNow: string;
    /** Translation key with a `:time` placeholder. */
    older: string;
}) {
    const locale = useLocale();
    const [now, setNow] = useState(() => Date.now());

    useEffect(() => {
        const interval = setInterval(() => setNow(Date.now()), AGE_TICK_MS);

        return () => clearInterval(interval);
    }, []);

    const minutes = Math.floor((now - cachedAt) / MINUTE_MS);

    return minutes < 1
        ? justNow
        : __(older, { time: formatMinutesAgo(minutes, locale) });
}

/** "5 minutes ago", "3 hours ago", "2 days ago", in the reader's language. */
function formatMinutesAgo(minutes: number, locale: string): string {
    const format = new Intl.RelativeTimeFormat(locale);
    const hours = Math.floor(minutes / 60);

    if (hours < 1) {
        return format.format(-minutes, 'minute');
    }

    return hours < 24
        ? format.format(-hours, 'hour')
        : format.format(-Math.floor(hours / 24), 'day');
}
