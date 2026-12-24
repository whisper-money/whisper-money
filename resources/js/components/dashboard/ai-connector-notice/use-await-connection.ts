import { status } from '@/routes/dashboard/ai-connector';
import { useHttp } from '@inertiajs/react';
import { useEffect, useEffectEvent } from 'react';

interface ConnectionStatus {
    connected: boolean;
    /** The connected app's name, when it is one we can vouch for. */
    app: string | null;
}

const INTERVAL_MS = 4000;

/** Five minutes of the page on screen; hidden time does not count. */
const MAX_CHECKS = 75;

/**
 * While `waiting`, asks the server whether an assistant is connected yet:
 * only with the page visible, at once when the user comes back to it (they
 * connect in another tab), and giving up after a few minutes.
 */
export function useAwaitConnection({
    waiting,
    onConnected,
    onGiveUp,
}: {
    waiting: boolean;
    onConnected: (app: string | null) => void;
    onGiveUp: () => void;
}): void {
    const http = useHttp<Record<string, never>, ConnectionStatus>({});
    const fetchStatus = useEffectEvent(() => http.get(status.url()));
    const connected = useEffectEvent(onConnected);
    const giveUp = useEffectEvent(onGiveUp);

    useEffect(() => {
        if (!waiting) {
            return;
        }

        let checks = 0;
        let stopped = false;
        let checking = false;
        let timer: ReturnType<typeof setTimeout>;

        const check = async () => {
            clearTimeout(timer);

            if (stopped || checking || document.visibilityState !== 'visible') {
                return;
            }

            if (checks >= MAX_CHECKS) {
                giveUp();

                return;
            }

            checks++;
            checking = true;
            // A failed check is only a missed beat: the next one answers.
            const answer = await fetchStatus().catch(() => null);
            checking = false;

            if (stopped) {
                return;
            }

            if (answer?.connected) {
                connected(answer.app);

                return;
            }

            timer = setTimeout(check, INTERVAL_MS);
        };

        timer = setTimeout(check, INTERVAL_MS);
        document.addEventListener('visibilitychange', check);

        return () => {
            stopped = true;
            clearTimeout(timer);
            document.removeEventListener('visibilitychange', check);
        };
    }, [waiting]);
}
