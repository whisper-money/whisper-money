import { StepButton } from '@/components/onboarding/step-button';
import {
    StepCheck,
    StepList,
    StepRow,
} from '@/components/onboarding/step-list';
import {
    StepCallout,
    StepError,
    StepFilled,
    StepScreen,
} from '@/components/onboarding/step-screen';
import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import {
    useOnboardingSummary,
    type OnboardingSummary,
} from '@/hooks/use-onboarding-summary';
import { captureEvent } from '@/lib/posthog';
import { target as targetRoute } from '@/routes/onboarding';
import {
    getCurrencySymbol,
    toMajorUnits,
    toMinorUnits,
} from '@/utils/currency';
import { __ } from '@/utils/i18n';
import axios from 'axios';
import { Minus, Plus } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

/** The stepper's granularity, in major units — the same coarseness as step 4. */
const STEP = 50;

/** Where the stepper opens: a tenth of the month, which most people keep. */
const DEFAULT_SHARE = 0.1;

interface StepTargetProps {
    /** The goal picked in step 2, which decides how the target is framed. */
    goal?: string;
    /** The user's own guess from step 4, in minor units. */
    spendingGuess?: number;
    /** On to the close, whether a target was set or declined. */
    onContinue: () => void;
}

/**
 * Step 10, and the first thing in the flow the user is asked to decide rather
 * than to hand over. It is built out of the two things they already gave: the
 * goal they picked in step 2 and the month step 7 read back to them.
 *
 * It is optional on purpose. Accounts, movements and categories were the
 * product's requirement; a target never was, and this sits at the end of a long
 * flow just after the user paid — the worst possible place for a wall.
 */
export function StepTarget({
    goal,
    spendingGuess,
    onContinue,
}: StepTargetProps) {
    const summary = useOnboardingSummary();
    const { formatAmount } = useFormatAmount();
    const onContinueRef = useRef(onContinue);
    onContinueRef.current = onContinue;

    // A summary that never arrived has nothing to say and no way to say it, so
    // it moves on the way the reveal does when its own numbers fail to land.
    useEffect(() => {
        if (summary === null) {
            onContinueRef.current();
        }
    }, [summary]);

    if (summary === undefined || summary === null) {
        return <TargetSkeleton />;
    }

    const spending = summary.monthly_spending;

    // Someone who brought a pension and a mortgage has no month to build a
    // target on. Step 5 promised them this screen — "your first target comes
    // out of it" — so it says why there is no number rather than vanishing
    // between the step before it and the step after.
    if (spending === null) {
        return <NoSpendingToTarget onContinue={onContinue} />;
    }

    const ceiling = targetCeiling(spending, summary.currency_code);

    // A month smaller than one step of the stepper leaves no target that keeps
    // a limit above zero, and a limit of nothing would make every sentence on
    // the screen absurd. It gets the same honest no rather than a fake number.
    if (ceiling < STEP) {
        return (
            <NoSpendingToTarget
                onContinue={onContinue}
                spending={formatAmount(spending, summary.currency_code, {
                    fractionDigits: 0,
                })}
            />
        );
    }

    return (
        <Target
            summary={summary}
            spending={spending}
            ceiling={ceiling}
            goal={goal}
            spendingGuess={spendingGuess}
            onContinue={onContinue}
        />
    );
}

/** The shape of the screen, while the month behind it is counted. */
function TargetSkeleton() {
    return (
        <StepScreen>
            <div className="flex flex-col gap-7">
                <div className="flex flex-col gap-2.5">
                    <Skeleton className="h-8 w-56" />
                    <Skeleton className="h-4 w-full" />
                    <Skeleton className="h-4 w-3/4" />
                </div>
                <Skeleton className="mx-auto h-16 w-40" />
                <Skeleton className="h-28 w-full" />
            </div>
        </StepScreen>
    );
}

/**
 * The largest target, in major units, that still leaves a limit above zero:
 * the last whole step strictly below the month's spending. Under one step
 * there is none.
 */
function targetCeiling(spending: number, currency: string): number {
    return Math.ceil(toMajorUnits(spending, currency) / STEP) * STEP - STEP;
}

/**
 * The step for a reader with balances but no spending behind them — a pension,
 * a mortgage, a broker, or a bank that has handed over nothing going out yet —
 * or with a month too small to cut a step out of.
 *
 * A target set on no spending would be a number the app invented, so none is
 * offered. What the screen owes them is the reason, because step 5 told them
 * this was coming and silence reads as a step that broke.
 */
function NoSpendingToTarget({
    onContinue,
    spending,
}: {
    onContinue: () => void;
    /** Formatted: the month that was read, when there was one but too small. */
    spending?: string;
}) {
    return (
        <StepScreen
            title={__('Your target can wait')}
            description={
                spending === undefined
                    ? __(
                          'A target is built on a month of real spending, and there isn’t one to read yet. Inventing a number here would only give you something to ignore.',
                      )
                    : __(
                          'Last month came to :spending, too little to set a limit below it. Inventing a number here would only give you something to ignore.',
                          { spending },
                      )
            }
            footer={<StepButton text={__('Continue')} onClick={onContinue} />}
        >
            <StepList>
                <StepRow
                    leading={<StepCheck />}
                    title={__('Nothing is missing')}
                    description={__(
                        'Everything you brought in is saved and on your dashboard.',
                    )}
                />
                <StepRow
                    leading={<StepCheck />}
                    title={__('It comes back on its own')}
                    description={__(
                        'Once a month of transactions is in, set one from Budgets in a couple of taps.',
                    )}
                />
            </StepList>
        </StepScreen>
    );
}

function Target({
    summary,
    spending,
    ceiling,
    goal,
    spendingGuess,
    onContinue,
}: {
    summary: OnboardingSummary;
    /** Minor units, positive: the month the reveal was written about. */
    spending: number;
    /** Major units: the largest target that leaves a limit above zero. */
    ceiling: number;
    goal?: string;
    spendingGuess?: number;
    onContinue: () => void;
}) {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const currency = summary.currency_code;
    const spendingMajor = toMajorUnits(spending, currency);

    const [amount, setAmount] = useState(() =>
        opening(summary.target, currency, spendingMajor, ceiling),
    );
    const [warn, setWarn] = useState(true);
    const [isSaving, setIsSaving] = useState(false);
    const [failed, setFailed] = useState(false);

    const money = (minor: number) =>
        formatAmount(minor, currency, { fractionDigits: 0 });
    const monthly = toMinorUnits(amount, currency);
    // What POST /onboarding/target turns the number into: a catch-all
    // budget whose limit is the month just read, less the target.
    const limit = Math.max(0, spending - monthly);

    const handleSet = () => {
        setIsSaving(true);
        setFailed(false);

        axios
            .post(targetRoute().url, { amount: monthly, warn })
            .then(() => {
                captureEvent('onboarding_target_set', {
                    amount: monthly,
                    spending,
                    warn,
                });
                onContinue();
            })
            .catch(() => {
                setFailed(true);
                setIsSaving(false);
            });
    };

    const handleDecline = () => {
        captureEvent('onboarding_target_declined', { spending });
        onContinue();
    };

    return (
        <StepScreen
            title={__('Your first target')}
            description={
                <Built
                    spending={money(spending)}
                    guess={
                        spendingGuess === undefined
                            ? undefined
                            : money(spendingGuess)
                    }
                    isEstimate={summary.spending_is_estimate}
                    goal={goal}
                />
            }
            footer={
                <>
                    {failed && (
                        <StepError>
                            {__(
                                'That target did not save. Try again, or carry on without one.',
                            )}
                        </StepError>
                    )}
                    <StepButton
                        text={__('Set my target')}
                        onClick={handleSet}
                        loading={isSaving}
                        loadingText={__('Setting it up…')}
                    />
                    <StepButton
                        text={__('Not yet')}
                        variant="ghost"
                        onClick={handleDecline}
                    />
                </>
            }
        >
            <div className="flex flex-col gap-5">
                <Stepper
                    amount={amount}
                    currency={currency}
                    locale={locale}
                    min={STEP}
                    max={ceiling}
                    onChange={setAmount}
                />

                <StepList>
                    <StepRow
                        title={__('Monthly spending limit')}
                        description={__(
                            'A budget that counts everything you spend',
                        )}
                        trailing={
                            <span className="text-[17px] font-semibold tabular-nums">
                                {money(limit)}
                            </span>
                        }
                    />
                    <StepRow
                        title={__('Warn me before I go over it')}
                        description={__("Not after, when it's a receipt")}
                        pressed={warn}
                        onClick={() => setWarn(!warn)}
                        trailing={warn ? <StepCheck /> : undefined}
                    />
                </StepList>

                <StepCallout>
                    <Comparison
                        spending={spending}
                        monthly={monthly}
                        limit={money(limit)}
                        warn={warn}
                    />
                </StepCallout>
            </div>
        </StepScreen>
    );
}

/**
 * The target the stepper opens on: the one already set, if the user is coming
 * back through, and otherwise a share of what they actually spend.
 */
function opening(
    existing: number | null,
    currency: string,
    spendingMajor: number,
    ceiling: number,
): number {
    // A target kept from an earlier, bigger month is held under this one's
    // ceiling too, so the limit it opens on is never zero.
    const wanted =
        existing !== null
            ? toMajorUnits(existing, currency)
            : Math.round((spendingMajor * DEFAULT_SHARE) / STEP) * STEP;

    return Math.min(Math.max(wanted, STEP), ceiling);
}

/**
 * The line that makes the target theirs: it is built on the month that actually
 * left the account, set against the month they thought. Not "what you spend":
 * nothing is categorized this early, so the figure carries the user's own
 * transfers with it, and the reveal two steps back says as much.
 *
 * A month made only of the figures typed in quick expenses never left any
 * account, so it is called what it is: the user's own numbers.
 *
 * Without a guess on file — a resumed run, mostly — the second half has nothing
 * to compare and is dropped.
 */
function Built({
    spending,
    guess,
    isEstimate,
    goal,
}: {
    spending: string;
    guess?: string;
    isEstimate: boolean;
    goal?: string;
}) {
    const strong = (amount: string) => (
        <span className="font-medium text-foreground">{amount}</span>
    );

    return (
        <>
            {guess === undefined ? (
                <StepFilled
                    sentence={
                        isEstimate
                            ? __(
                                  'Built on the :spending you typed for last month.',
                              )
                            : __(
                                  'Built on the :spending that left the account last month.',
                              )
                    }
                    values={{ spending: strong(spending) }}
                />
            ) : (
                <StepFilled
                    sentence={
                        isEstimate
                            ? __(
                                  'Built on the :spending you typed for last month, not the :guess you thought.',
                              )
                            : __(
                                  'Built on the :spending that left the account last month, not the :guess you thought.',
                              )
                    }
                    values={{
                        spending: strong(spending),
                        guess: strong(guess),
                    }}
                />
            )}{' '}
            {framing(goal)}
        </>
    );
}

/**
 * The half of the line that belongs to step 2, which promised this answer would
 * decide "what your first target will be". A target that reads the same for
 * someone paying down a debt and someone saving for a year off would make that
 * a lie, so the goal picks the sentence.
 */
function framing(goal: string | undefined): string {
    switch (goal) {
        case 'debt':
            return __('Every month you hold it is a month off what you owe.');
        case 'save-for':
            return __('Small enough to keep, and it adds up on its own.');
        case 'understand':
            return __('A number to hold it against, now that you can see it.');
        default:
            return __('Start small enough to keep.');
    }
}

/**
 * What the target is worth against the month it was built on, and what the app
 * will do about it. Measured against the whole month rather than any slice of
 * it: the limit covers every movement, so that is the only base the share is
 * true of.
 */
function Comparison({
    spending,
    monthly,
    limit,
    warn,
}: {
    spending: number;
    monthly: number;
    limit: string;
    warn: boolean;
}) {
    const strong = (text: string) => (
        <span className="font-medium text-foreground">{text}</span>
    );

    return (
        <>
            <StepFilled
                sentence={__("That's :share less than last month.")}
                values={{
                    share: strong(`${Math.round((monthly / spending) * 100)}%`),
                }}
            />{' '}
            {warn ? (
                <StepFilled
                    sentence={__(
                        "We'll warn you before your spending goes over :limit.",
                    )}
                    values={{ limit: strong(limit) }}
                />
            ) : (
                __('You can follow it, and change it, from your budgets.')
            )}
        </>
    );
}

/** The number itself, and the two ways to move it. */
function Stepper({
    amount,
    currency,
    locale,
    min,
    max,
    onChange,
}: {
    amount: number;
    currency: string;
    locale: string;
    min: number;
    max: number;
    onChange: (amount: number) => void;
}) {
    const nudge = (by: number) =>
        onChange(Math.min(Math.max(amount + by, min), max));

    return (
        <div className="flex items-center justify-between gap-4 pt-1">
            <Button
                variant="outline"
                size="icon"
                className="size-11 shrink-0 rounded-full"
                aria-label={__('Lower the target')}
                disabled={amount <= min}
                onClick={() => nudge(-STEP)}
            >
                <Minus className="size-5" />
            </Button>

            <div
                className="flex flex-col items-center gap-0.5"
                aria-live="polite"
            >
                <div className="flex items-baseline gap-1">
                    <span className="text-2xl leading-none font-medium text-muted-foreground">
                        {getCurrencySymbol(currency)}
                    </span>
                    <span className="text-[52px] leading-none font-semibold tracking-[-0.04em] tabular-nums">
                        {new Intl.NumberFormat(locale, {
                            maximumFractionDigits: 0,
                        }).format(amount)}
                    </span>
                </div>
                {/* The number is the cut, not the limit: nothing is moved or
                    put aside, the month's spending is capped this much lower.
                    The limit it produces is named in the row underneath. */}
                <span className="text-[13px] text-muted-foreground">
                    {__('less spending a month')}
                </span>
            </div>

            <Button
                variant="outline"
                size="icon"
                className="size-11 shrink-0 rounded-full"
                aria-label={__('Raise the target')}
                disabled={amount >= max}
                onClick={() => nudge(STEP)}
            >
                <Plus className="size-5" />
            </Button>
        </div>
    );
}
