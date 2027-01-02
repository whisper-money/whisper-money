import { index as chargesIndex } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringChargeCandidateController';
import { index } from '@/actions/App/Http/Controllers/Forecast/ForecastRecurringLinkCandidateController';
import {
    type RecurringChargeCandidates,
    type RecurringLinkCandidates,
} from '@/types/forecast';
import { useEffect, useState } from 'react';

const DEBOUNCE_MS = 300;

type CandidatesState<T> =
    | { status: 'loading' }
    | { status: 'error' }
    | {
          status: 'loaded';
          /** What they were searched with, which trails what is typed. */
          search: string;
          candidates: T;
      };

interface Candidates<T> {
    state: CandidatesState<T>;
    retry: () => void;
}

/** The transactions that can be added to a charge. */
export function useRecurringLinkCandidates(
    key: string,
    search: string,
): Candidates<RecurringLinkCandidates> {
    return useCandidates(index.url(key, { query: { search } }), search);
}

/** The charges a transaction can be added to. */
export function useRecurringChargeCandidates(
    transactionId: string,
): Candidates<RecurringChargeCandidates> {
    return useCandidates(chargesIndex.url(transactionId), '');
}

/**
 * What a picker offers, asked again 300ms after the search changes. The last
 * answer stays until the new one comes.
 */
function useCandidates<T>(url: string, search: string): Candidates<T> {
    const [state, setState] = useState<CandidatesState<T>>({
        status: 'loading',
    });
    const [attempt, setAttempt] = useState(0);

    useEffect(() => {
        const controller = new AbortController();
        const load = async () => {
            try {
                const response = await fetch(url, {
                    headers: { Accept: 'application/json' },
                    signal: controller.signal,
                });

                if (!response.ok) {
                    throw new Error(`HTTP ${response.status}`);
                }

                const candidates: T = await response.json();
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
    }, [url, search, attempt]);

    const retry = () => {
        setState({ status: 'loading' });
        setAttempt((count) => count + 1);
    };

    return { state, retry };
}
