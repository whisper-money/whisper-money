import { index } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringLinkCandidateController';
import { type RecurringLinkCandidates } from '@/types/forecast';
import { useEffect, useState } from 'react';

const DEBOUNCE_MS = 300;

export type RecurringLinkCandidatesState =
    | { status: 'loading' }
    | { status: 'error' }
    | {
          status: 'loaded';
          /** What they were searched with, which trails what is typed. */
          search: string;
          candidates: RecurringLinkCandidates;
      };

/**
 * The transactions that can be added to a charge, asked again 300ms after the
 * search changes. The last ones stay until the new ones come.
 */
export function useRecurringLinkCandidates(
    key: string,
    search: string,
): { state: RecurringLinkCandidatesState; retry: () => void } {
    const [state, setState] = useState<RecurringLinkCandidatesState>({
        status: 'loading',
    });
    const [attempt, setAttempt] = useState(0);

    useEffect(() => {
        const controller = new AbortController();
        const load = async () => {
            try {
                const response = await fetch(
                    index.url(key, { query: { search } }),
                    {
                        headers: { Accept: 'application/json' },
                        signal: controller.signal,
                    },
                );

                if (!response.ok) {
                    throw new Error(`HTTP ${response.status}`);
                }

                const candidates: RecurringLinkCandidates =
                    await response.json();
                setState({ status: 'loaded', search, candidates });
            } catch {
                if (!controller.signal.aborted) {
                    setState({ status: 'error' });
                }
            }
        };
        const timer = setTimeout(load, search === '' ? 0 : DEBOUNCE_MS);

        return () => {
            clearTimeout(timer);
            controller.abort();
        };
    }, [key, search, attempt]);

    const retry = () => {
        setState({ status: 'loading' });
        setAttempt((count) => count + 1);
    };

    return { state, retry };
}
