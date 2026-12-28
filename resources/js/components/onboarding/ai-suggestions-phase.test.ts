import type { AiSuggestion } from '@/components/onboarding/ai-suggestion-card';
import { describe, expect, it } from 'vitest';
import {
    aiSuggestionsPhase,
    type AiSuggestionsPhase,
    type SuggestionState,
} from './ai-suggestions-phase';

const suggestion = { id: 's1' } as AiSuggestion;
const summary = { rules_created: 1, transactions_categorized: 2 };

/** A finished run with a rule to review: the bottom of the precedence. */
function reviewable(overrides: Partial<SuggestionState> = {}): SuggestionState {
    return {
        available: true,
        consented: true,
        previously_consented: true,
        requires_upgrade: false,
        eligible: true,
        transaction_count: 400,
        estimate_count: 0,
        min_transactions: 50,
        auto_select_confidence: 0.8,
        throttled: false,
        throttled_until: null,
        run: run('completed'),
        suggestions: [suggestion],
        ...overrides,
    };
}

function run(status: string): NonNullable<SuggestionState['run']> {
    return {
        id: 'run-1',
        status,
        merchants_considered: 10,
        suggestions_count: 1,
    };
}

type Input = Parameters<typeof aiSuggestionsPhase>[0];

const settled: Input = {
    state: reviewable(),
    summary: null,
    busy: false,
    gaveUp: null,
    needsPlan: false,
    asksToPayOnlyWithData: false,
};

const cases: [string, Partial<Input>, AiSuggestionsPhase['kind']][] = [
    // One reason at a time.
    ['a finished run with rules', {}, 'review'],
    ['rules just created', { summary }, 'applied'],
    ['nothing loaded yet', { state: null }, 'generating'],
    ['a request on its way', { busy: true }, 'generating'],
    [
        'a pending run',
        { state: reviewable({ run: run('pending') }) },
        'generating',
    ],
    [
        'a processing run',
        { state: reviewable({ run: run('processing') }) },
        'generating',
    ],
    ['no plan', { needsPlan: true }, 'gate'],
    [
        'too few movements',
        { state: reviewable({ eligible: false }) },
        'not_enough',
    ],
    ['no consent', { state: reviewable({ consented: false }) }, 'consent'],
    ['a timeout', { gaveUp: 'timeout' }, 'failed'],
    ['a request that failed', { gaveUp: 'request_failed' }, 'failed'],
    ['a failed run', { state: reviewable({ run: run('failed') }) }, 'failed'],
    [
        'no suggestions',
        { state: reviewable({ suggestions: [] }) },
        'nothing_found',
    ],
    [
        'no run and no suggestions',
        { state: reviewable({ run: null, suggestions: [] }) },
        'nothing_found',
    ],

    // Several at once: the precedence.
    [
        'rules created, over everything else',
        {
            summary,
            state: null,
            busy: true,
            gaveUp: 'timeout',
            needsPlan: true,
        },
        'applied',
    ],
    [
        'nothing loaded, over a missing plan',
        { state: null, needsPlan: true },
        'generating',
    ],
    [
        'a run in flight, over a missing plan',
        { state: reviewable({ run: run('processing') }), needsPlan: true },
        'generating',
    ],
    [
        'a request on its way, over a missing consent',
        { state: reviewable({ consented: false }), busy: true },
        'generating',
    ],
    [
        'a request on its way, over a failed run',
        { state: reviewable({ run: run('failed') }), busy: true },
        'generating',
    ],
    [
        'a timeout, over a run that still says processing',
        { state: reviewable({ run: run('processing') }), gaveUp: 'timeout' },
        'failed',
    ],
    [
        'a timeout, over a request on its way',
        { busy: true, gaveUp: 'timeout' },
        'failed',
    ],
    [
        'a timeout before anything loaded',
        { state: null, gaveUp: 'timeout' },
        'blank',
    ],
    ['no plan, over a timeout', { needsPlan: true, gaveUp: 'timeout' }, 'gate'],
    [
        'no plan, over too few movements and no consent',
        {
            state: reviewable({ eligible: false, consented: false }),
            needsPlan: true,
        },
        'gate',
    ],
    [
        'no plan and nothing imported, while Pro is asked for anyway',
        { state: reviewable({ transaction_count: 0 }), needsPlan: true },
        'gate',
    ],
    [
        'no plan and nothing imported, once Pro waits for data',
        {
            state: reviewable({ transaction_count: 0 }),
            needsPlan: true,
            asksToPayOnlyWithData: true,
        },
        'blank',
    ],
    [
        'no plan and some data, once Pro waits for data',
        { needsPlan: true, asksToPayOnlyWithData: true },
        'gate',
    ],
    [
        'nothing imported with a plan, once Pro waits for data',
        {
            state: reviewable({ transaction_count: 0, eligible: false }),
            asksToPayOnlyWithData: true,
        },
        'not_enough',
    ],
    [
        'too few movements, over no consent',
        { state: reviewable({ eligible: false, consented: false }) },
        'not_enough',
    ],
    [
        'too few movements, over a timeout',
        { state: reviewable({ eligible: false }), gaveUp: 'timeout' },
        'not_enough',
    ],
    [
        'no consent, over a failed run',
        { state: reviewable({ consented: false, run: run('failed') }) },
        'consent',
    ],
    [
        'no consent, over a timeout',
        { state: reviewable({ consented: false }), gaveUp: 'timeout' },
        'consent',
    ],
    [
        'a failed request, over a run that still says processing',
        {
            state: reviewable({ run: run('processing') }),
            gaveUp: 'request_failed',
        },
        'failed',
    ],
    [
        'a failed request, over having no run',
        {
            state: reviewable({ run: null, suggestions: [] }),
            gaveUp: 'request_failed',
        },
        'failed',
    ],
    [
        'a failed request, over a consent the state has not caught up with',
        {
            state: reviewable({ consented: false }),
            gaveUp: 'request_failed',
        },
        'failed',
    ],
    [
        'too few movements, over a failed request',
        {
            state: reviewable({ eligible: false }),
            gaveUp: 'request_failed',
        },
        'not_enough',
    ],
    [
        'a failed run, over having no suggestions',
        { state: reviewable({ run: run('failed'), suggestions: [] }) },
        'failed',
    ],
    [
        'a timeout, over an empty run',
        {
            state: reviewable({ run: run('empty'), suggestions: [] }),
            gaveUp: 'timeout',
        },
        'failed',
    ],
    [
        'an empty run, over suggestions that came with it',
        { state: reviewable({ run: run('empty') }) },
        'nothing_found',
    ],
    [
        'suggestions without a run',
        { state: reviewable({ run: null }) },
        'review',
    ],
];

describe('aiSuggestionsPhase', () => {
    it.each(cases)('%s', (_name, overrides, kind) => {
        expect(aiSuggestionsPhase({ ...settled, ...overrides }).kind).toBe(
            kind,
        );
    });

    it('tells a timeout from a run that failed on its own', () => {
        const state = reviewable({ run: run('failed') });

        expect(
            aiSuggestionsPhase({ ...settled, state, gaveUp: 'timeout' }),
        ).toEqual({ kind: 'failed', state, timedOut: true });
        expect(aiSuggestionsPhase({ ...settled, state })).toEqual({
            kind: 'failed',
            state,
            timedOut: false,
        });
        expect(
            aiSuggestionsPhase({ ...settled, state, gaveUp: 'request_failed' }),
        ).toEqual({ kind: 'failed', state, timedOut: false });
    });
});
