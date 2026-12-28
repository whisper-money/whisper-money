import type { AiSuggestion } from '@/components/onboarding/ai-suggestion-card';

export interface SuggestionState {
    available: boolean;
    consented: boolean;
    /** Whether we are asking for consent or asking for it again. */
    previously_consented: boolean;
    requires_upgrade: boolean;
    eligible: boolean;
    /** Real movements: the onboarding estimates are left out. */
    transaction_count: number;
    /** The onboarding estimates, already sorted and of no use to the AI. */
    estimate_count: number;
    min_transactions: number;
    auto_select_confidence: number;
    throttled: boolean;
    throttled_until: string | null;
    run: {
        id: string;
        status: string;
        merchants_considered: number;
        suggestions_count: number;
    } | null;
    suggestions: AiSuggestion[];
}

export interface AcceptSummary {
    rules_created: number;
    transactions_categorized: number;
}

/** Why the client stopped waiting: the run took too long, or asking for it failed. */
export type GaveUp = 'timeout' | 'request_failed';

interface PhaseInput {
    /** What the server last said, or null until the first answer. */
    state: SuggestionState | null;
    /** The rules just created, once the user has applied them. */
    summary: AcceptSummary | null;
    /** A consent or a generate request is on its way. */
    busy: boolean;
    /** Null while the latest attempt still stands. */
    gaveUp: GaveUp | null;
    needsPlan: boolean;
    asksToPayOnlyWithData: boolean;
}

/** The one screen the step is on, with the data that screen reads. */
export type AiSuggestionsPhase =
    | { kind: 'applied'; summary: AcceptSummary }
    | { kind: 'generating'; state: SuggestionState | null }
    | { kind: 'blank' }
    | { kind: 'gate'; state: SuggestionState }
    | { kind: 'not_enough'; state: SuggestionState }
    | { kind: 'consent'; state: SuggestionState }
    | { kind: 'failed'; state: SuggestionState; timedOut: boolean }
    | { kind: 'nothing_found'; state: SuggestionState }
    | { kind: 'review'; state: SuggestionState };

export function isRunning(state: SuggestionState | null): boolean {
    return (
        state?.run?.status === 'pending' || state?.run?.status === 'processing'
    );
}

/** Several of these can hold at once, so the order of the checks is the precedence. */
export function aiSuggestionsPhase({
    state,
    summary,
    busy,
    gaveUp,
    needsPlan,
    asksToPayOnlyWithData,
}: PhaseInput): AiSuggestionsPhase {
    if (summary) {
        return { kind: 'applied', summary };
    }

    if (!gaveUp && (!state || busy || isRunning(state))) {
        return { kind: 'generating', state };
    }

    // Unreachable in practice: the client only gives up after state has loaded.
    if (!state) {
        return { kind: 'blank' };
    }

    // Nothing below this is reachable without a plan: the run costs money per
    // user, the consent screen is the plan's own disclosure, and the rules are
    // what the plan buys. The gate is the step for this user.
    if (needsPlan) {
        // With nothing imported there is nothing to pay for yet, and the step
        // is already on its way out.
        return asksToPayOnlyWithData && state.transaction_count === 0
            ? { kind: 'blank' }
            : { kind: 'gate', state };
    }

    // Asking to send movements that are too few to read would be a promise
    // with nothing behind it, so a user below the minimum goes straight here.
    if (!state.eligible) {
        return { kind: 'not_enough', state };
    }

    // A run is only asked for once the consent is stored, so after a failed
    // request a state without one is just older than the consent.
    if (!state.consented && gaveUp !== 'request_failed') {
        return { kind: 'consent', state };
    }

    if (gaveUp || state.run?.status === 'failed') {
        return { kind: 'failed', state, timedOut: gaveUp === 'timeout' };
    }

    if (state.run?.status === 'empty' || state.suggestions.length === 0) {
        return { kind: 'nothing_found', state };
    }

    return { kind: 'review', state };
}
