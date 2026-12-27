import { useOfflineStatus } from '@/hooks/use-offline-status';
import { formatMinutesAgo } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { RefreshCw, WifiOff } from 'lucide-react';
import { useEffect, useState, type ReactNode } from 'react';

/**
 * How long a cached page may take to refresh before we say so: most refreshes
 * land well within it.
 */
const UPDATING_DELAY_MS = 2_000;

/**
 * How long the server may seem out of reach before we say so while the browser
 * still has a connection: one dropped request is cleared by the next probe
 * (`installConnectionRecovery()`).
 */
const UNREACHABLE_DELAY_MS = 1_000;

const AGE_TICK_MS = 30_000;

const MINUTE_MS = 60_000;

/**
 * Says, on every app page, that the data on screen may be old: because there
 * is no connection, or because its refresh is taking a while. Nothing at all
 * when online and fresh.
 */
export function OfflineBanner() {
    const { isOnline } = useOfflineStatus();

    return (
        <>
            {/* Always mounted, so a screen reader hears it fill, and on its
                own: the visible age changes every minute. */}
            <span role="status" className="sr-only">
                {!isOnline && __('Offline')}
            </span>
            <Notice />
        </>
    );
}

function Notice() {
    const { isOnline, cachedAt } = useOfflineStatus();

    if (!isOnline) {
        return (
            <After
                key="offline"
                delay={navigator.onLine ? UNREACHABLE_DELAY_MS : 0}
            >
                <div
                    className="flex items-center justify-center gap-2 bg-muted px-5 py-2 text-sm text-muted-foreground"
                    data-testid="offline-banner"
                >
                    <WifiOff className="size-4 shrink-0" aria-hidden />
                    <span>
                        {cachedAt === null ? (
                            __('Offline')
                        ) : (
                            <DataAge
                                key={cachedAt}
                                cachedAt={cachedAt}
                                momentAgo={__(
                                    'Offline · data from a moment ago',
                                )}
                                older="Offline · data from :time"
                            />
                        )}
                    </span>
                </div>
            </After>
        );
    }

    if (cachedAt === null) {
        return null;
    }

    return (
        // Takes no height, in the page's own top padding, so nothing moves
        // when it comes and goes.
        <After key={cachedAt} delay={UPDATING_DELAY_MS}>
            <div className="pointer-events-none relative z-10 h-0">
                <div
                    className="absolute inset-x-0 top-1 flex items-center justify-center gap-1.5 text-xs text-muted-foreground"
                    data-testid="updating-notice"
                >
                    <RefreshCw className="size-3 shrink-0" aria-hidden />
                    <DataAge
                        cachedAt={cachedAt}
                        momentAgo={__('Updating...')}
                        older="Updating · data from :time"
                    />
                </div>
            </div>
        </After>
    );
}

function After({ delay, children }: { delay: number; children: ReactNode }) {
    const [isDue, setIsDue] = useState(delay === 0);

    useEffect(() => {
        const timeout = setTimeout(() => setIsDue(true), delay);

        return () => clearTimeout(timeout);
    }, [delay]);

    return isDue ? children : null;
}

/** The sentence with how long ago the data was cached, kept current while open. */
function DataAge({
    cachedAt,
    momentAgo,
    older,
}: {
    cachedAt: number;
    momentAgo: string;
    /** Translation key with a `:time` placeholder. */
    older: string;
}) {
    const [now, setNow] = useState(() => Date.now());

    useEffect(() => {
        const interval = setInterval(() => setNow(Date.now()), AGE_TICK_MS);

        return () => clearInterval(interval);
    }, []);

    const minutes = Math.floor((now - cachedAt) / MINUTE_MS);

    return minutes < 1
        ? momentAgo
        : __(older, { time: formatMinutesAgo(minutes) });
}
