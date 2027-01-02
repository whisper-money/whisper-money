import { show } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringChargeController';
import {
    type ForecastRecurringCharge,
    type RecurringChargeHistory,
} from '@/types/forecast';
import { __ } from '@/utils/i18n';
import { useEffect, useState } from 'react';
import { toast } from 'sonner';

export type RecurringChargeHistoryState =
    | { status: 'loading' }
    | { status: 'error' }
    | { status: 'loaded'; history: RecurringChargeHistory };

/** Fails when the server doesn't answer with it. */
export async function fetchRecurringChargeHistory(
    key: string,
    signal?: AbortSignal,
): Promise<RecurringChargeHistory> {
    const response = await fetch(show.url(key), {
        headers: { Accept: 'application/json' },
        signal,
    });

    if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
    }

    return response.json();
}

/**
 * A charge's last 12 months, loaded when the panel opens it rather than sent
 * with every charge; a failure says so in a toast, and `retry` asks again.
 * The charges coming again after a change bring a new `charge`, which loads it
 * again under the one shown. Mount it anew for another charge.
 */
export function useRecurringChargeHistory(charge: ForecastRecurringCharge): {
    state: RecurringChargeHistoryState;
    retry: () => void;
} {
    const [state, setState] = useState<RecurringChargeHistoryState>({
        status: 'loading',
    });
    const [attempt, setAttempt] = useState(0);

    useEffect(() => {
        const controller = new AbortController();
        setState((current) =>
            current.status === 'loaded' ? current : { status: 'loading' },
        );

        fetchRecurringChargeHistory(charge.key, controller.signal)
            .then((history) => setState({ status: 'loaded', history }))
            .catch(() => {
                if (controller.signal.aborted) {
                    return;
                }

                // What it showed before is still about right.
                setState((current) =>
                    current.status === 'loaded' ? current : { status: 'error' },
                );
                toast.error(__('Could not load this charge.'));
            });

        return () => controller.abort();
    }, [charge, attempt]);

    return { state, retry: () => setAttempt((count) => count + 1) };
}
