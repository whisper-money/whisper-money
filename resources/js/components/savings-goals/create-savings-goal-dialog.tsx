import { store } from '@/actions/App/Http/Controllers/SavingsGoalController';
import { CreatePlaceholderCard } from '@/components/shared/create-placeholder-card';
import { AmountInput } from '@/components/ui/amount-input';
import { Button } from '@/components/ui/button';
import {
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
    DialogTrigger,
} from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { Label as UILabel } from '@/components/ui/label';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { useControllableOpen } from '@/hooks/use-controllable-open';
import { useLocale } from '@/hooks/use-locale';
import { startsLate } from '@/lib/monthly-savings';
import { AutoTagAccount, SavingsGoalKind } from '@/types/savings-goal';
import { formatMonthYear, todayDateString } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import React, { useEffect, useState } from 'react';
import { firstFreeAccountId } from './auto-tag-account-select';
import { CountingStep } from './counting-step';
import {
    AutoTagFields,
    isMonthlyTargetValid,
    MonthlyTargetFields,
    monthlyTargetPayload,
    MonthlyTargetValue,
    ReminderField,
} from './monthly/monthly-goal-fields';
import {
    countingPayload,
    CountingValue,
    isCountingValid,
    resolveCounting,
} from './savings-goal-counting-fields';

const EMPTY_COUNTING: CountingValue = {
    method: 'account',
    accountId: '',
    countBalance: false,
};

const EMPTY_MONTHLY_TARGET: MonthlyTargetValue = {
    type: 'amount',
    amount: 0,
    rate: '',
};

interface Props {
    className?: string;
    currencyCode?: string;
    trigger?: React.ReactNode;
    open?: boolean;
    onOpenChange?: (open: boolean) => void;
    /** Where the month-end reminder starts: the user's default from settings. */
    reminderDefault?: boolean;
}

export function CreateSavingsGoalDialog({
    className = '',
    currencyCode = 'USD',
    trigger,
    open,
    onOpenChange,
    reminderDefault = true,
}: Props) {
    const {
        open: dialogOpen,
        setOpen: setDialogOpen,
        isControlled,
    } = useControllableOpen({ open, onOpenChange });

    const locale = useLocale();
    // Loaded on demand: the server sends just the active space's savings
    // accounts, the same set it validates the choice against.
    const { autoTagAccounts } = usePage<{
        autoTagAccounts?: AutoTagAccount[];
    }>().props;
    const savingsAccounts = autoTagAccounts ?? [];

    const [kind, setKind] = useState<SavingsGoalKind>('one_off');
    const [monthlyTarget, setMonthlyTarget] =
        useState<MonthlyTargetValue>(EMPTY_MONTHLY_TARGET);
    // Off by default: the rule tags every inflow into the account, which the
    // user should opt into knowingly.
    const [autoTag, setAutoTag] = useState(false);
    const [autoTagAccountId, setAutoTagAccountId] = useState('');
    const [notifyReminder, setNotifyReminder] = useState(reminderDefault);
    const [name, setName] = useState('');
    const [targetAmount, setTargetAmount] = useState<number>(0);
    const [initialAmount, setInitialAmount] = useState<number>(0);
    const [targetDate, setTargetDate] = useState<string>('');
    const [counting, setCounting] = useState<CountingValue>(EMPTY_COUNTING);
    // A one-off goal is set up in two steps: its target, then how we count it.
    const [step, setStep] = useState<'details' | 'counting'>('details');
    const [isSubmitting, setIsSubmitting] = useState(false);
    const [errors, setErrors] = useState<Record<string, string>>({});

    const today = todayDateString();
    const isMonthly = kind === 'monthly';

    useEffect(() => {
        if (dialogOpen && autoTagAccounts === undefined) {
            router.reload({ only: ['autoTagAccounts'] });
        }
    }, [dialogOpen, autoTagAccounts]);

    const tagAccountId =
        autoTagAccountId || firstFreeAccountId(savingsAccounts);
    const resolvedCounting = resolveCounting(counting, autoTagAccounts);
    const isCountingStep = !isMonthly && step === 'counting';

    const payload = () =>
        isMonthly
            ? {
                  name,
                  kind,
                  ...monthlyTargetPayload(monthlyTarget),
                  notify_on_month_end_reminder: notifyReminder,
                  auto_tag: autoTag,
                  auto_tag_account_id: autoTag ? tagAccountId || null : null,
              }
            : {
                  name,
                  kind,
                  target_amount: targetAmount,
                  initial_amount: initialAmount,
                  target_date: targetDate || null,
                  ...countingPayload(resolvedCounting),
              };

    const reset = () => {
        setKind('one_off');
        setMonthlyTarget(EMPTY_MONTHLY_TARGET);
        setAutoTag(false);
        setAutoTagAccountId('');
        setNotifyReminder(reminderDefault);
        setName('');
        setTargetAmount(0);
        setInitialAmount(0);
        setTargetDate('');
        setCounting(EMPTY_COUNTING);
        setStep('details');
        setErrors({});
    };

    const isValid =
        !!name &&
        (isMonthly
            ? isMonthlyTargetValid(monthlyTarget) &&
              (!autoTag || !!tagAccountId)
            : targetAmount > 0);

    const submitLabel = () => {
        if (isSubmitting) {
            return __('Creating...');
        }

        if (isMonthly) {
            return __('Create Savings Goal');
        }

        return isCountingStep ? __('Create goal') : __('Next');
    };

    const handleSubmit = (e: React.FormEvent) => {
        e.preventDefault();

        if (!isMonthly && step === 'details') {
            setStep('counting');

            return;
        }

        setErrors({});
        setIsSubmitting(true);

        router.post(store().url, payload(), {
            onSuccess: () => {
                reset();
                setDialogOpen(false);
            },
            onError: (formErrors) => {
                setErrors(formErrors as Record<string, string>);
                // Back to the step that holds the field the server refused.
                if (!('auto_tag_account_id' in formErrors)) {
                    setStep('details');
                }
            },
            onFinish: () => setIsSubmitting(false),
        });
    };

    return (
        <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
            {trigger !== undefined ? (
                <DialogTrigger asChild>{trigger}</DialogTrigger>
            ) : isControlled ? null : (
                <DialogTrigger asChild>
                    <CreatePlaceholderCard className={className}>
                        {__('Create Savings Goal')}
                    </CreatePlaceholderCard>
                </DialogTrigger>
            )}
            <DialogContent className="sm:max-w-[500px]">
                <form onSubmit={handleSubmit}>
                    {isCountingStep ? (
                        <CountingStep
                            name={name}
                            targetAmount={targetAmount}
                            initialAmount={initialAmount}
                            targetDate={targetDate}
                            currencyCode={currencyCode}
                            counting={resolvedCounting}
                            onCountingChange={setCounting}
                            savingsAccounts={autoTagAccounts}
                            error={errors.auto_tag_account_id}
                        />
                    ) : (
                        <>
                            <DialogHeader>
                                <DialogTitle>
                                    {__('Create Savings Goal')}
                                </DialogTitle>
                                <DialogDescription>
                                    {isMonthly
                                        ? __(
                                              'Set how much to put aside every month. A label with the same name marks your contributions.',
                                          )
                                        : __(
                                              'Set a target to save toward. Next, choose how we count what you save.',
                                          )}
                                </DialogDescription>
                            </DialogHeader>

                            <div className="space-y-6 py-4">
                                <div className="space-y-2">
                                    <UILabel>{__('Type')}</UILabel>
                                    <ToggleGroup
                                        type="single"
                                        variant="outline"
                                        value={kind}
                                        onValueChange={(value) =>
                                            value &&
                                            setKind(value as SavingsGoalKind)
                                        }
                                        aria-label={__('Type')}
                                        className="grid w-full grid-cols-2"
                                    >
                                        <ToggleGroupItem value="one_off">
                                            {__('One-off (with a target)')}
                                        </ToggleGroupItem>
                                        <ToggleGroupItem value="monthly">
                                            {__('Monthly (recurring)')}
                                        </ToggleGroupItem>
                                    </ToggleGroup>
                                </div>

                                <div className="space-y-2">
                                    <UILabel htmlFor="goal-name">
                                        {__('Goal Name')}
                                    </UILabel>
                                    <Input
                                        id="goal-name"
                                        value={name}
                                        onChange={(e) =>
                                            setName(e.target.value)
                                        }
                                        placeholder={__('e.g., New car')}
                                        required
                                    />
                                    {errors.name && (
                                        <p className="text-sm text-destructive">
                                            {errors.name}
                                        </p>
                                    )}
                                </div>

                                {isMonthly ? (
                                    <>
                                        <MonthlyTargetFields
                                            idPrefix="goal"
                                            value={monthlyTarget}
                                            onChange={setMonthlyTarget}
                                            currencyCode={currencyCode}
                                            errors={errors}
                                        />
                                        <AutoTagFields
                                            enabled={autoTag}
                                            onEnabledChange={setAutoTag}
                                            accountId={tagAccountId}
                                            onAccountChange={
                                                setAutoTagAccountId
                                            }
                                            savingsAccounts={autoTagAccounts}
                                            error={errors.auto_tag_account_id}
                                        />
                                        <ReminderField
                                            id="goal-reminder"
                                            checked={notifyReminder}
                                            onChange={setNotifyReminder}
                                        />
                                        <p className="rounded-md bg-muted p-3 text-sm text-muted-foreground">
                                            {startsLate(new Date())
                                                ? __(
                                                      ':month will be a partial month, since it is almost over: the first verdict comes next month. Each month is judged against the target in force that month.',
                                                      {
                                                          month: formatMonthYear(
                                                              new Date(),
                                                              locale,
                                                          ),
                                                      },
                                                  )
                                                : __(
                                                      'Starts in :month. Each month is judged against the target in force that month.',
                                                      {
                                                          month: formatMonthYear(
                                                              new Date(),
                                                              locale,
                                                          ),
                                                      },
                                                  )}
                                        </p>
                                    </>
                                ) : (
                                    <>
                                        <div className="space-y-2">
                                            <UILabel htmlFor="goal-target">
                                                {__('Target Amount')}
                                            </UILabel>
                                            <AmountInput
                                                id="goal-target"
                                                value={targetAmount}
                                                onChange={setTargetAmount}
                                                currencyCode={currencyCode}
                                                commitOnChange
                                            />
                                            {errors.target_amount && (
                                                <p className="text-sm text-destructive">
                                                    {errors.target_amount}
                                                </p>
                                            )}
                                        </div>

                                        <div className="space-y-2">
                                            <UILabel htmlFor="goal-initial">
                                                {__('Already Saved')}{' '}
                                                <span className="text-muted-foreground">
                                                    {__('(optional)')}
                                                </span>
                                            </UILabel>
                                            <AmountInput
                                                id="goal-initial"
                                                value={initialAmount}
                                                onChange={setInitialAmount}
                                                currencyCode={currencyCode}
                                            />
                                            <p className="text-sm text-muted-foreground">
                                                {__(
                                                    'What you had already put aside before creating this goal. Linked transactions add on top of it.',
                                                )}
                                            </p>
                                            {errors.initial_amount && (
                                                <p className="text-sm text-destructive">
                                                    {errors.initial_amount}
                                                </p>
                                            )}
                                        </div>

                                        <div className="space-y-2">
                                            <UILabel htmlFor="goal-target-date">
                                                {__('Target Date')}{' '}
                                                <span className="text-muted-foreground">
                                                    {__('(optional)')}
                                                </span>
                                            </UILabel>
                                            <Input
                                                id="goal-target-date"
                                                type="date"
                                                min={today}
                                                max="2100-01-01"
                                                value={targetDate}
                                                onChange={(e) =>
                                                    setTargetDate(
                                                        e.target.value,
                                                    )
                                                }
                                            />
                                            <p className="text-sm text-muted-foreground">
                                                {__(
                                                    'When you’d like to reach 100% of your goal.',
                                                )}
                                            </p>
                                            {errors.target_date && (
                                                <p className="text-sm text-destructive">
                                                    {errors.target_date}
                                                </p>
                                            )}
                                        </div>
                                    </>
                                )}
                            </div>
                        </>
                    )}

                    <DialogFooter>
                        <Button
                            type="button"
                            variant="outline"
                            onClick={() =>
                                isCountingStep
                                    ? setStep('details')
                                    : setDialogOpen(false)
                            }
                        >
                            {isCountingStep ? __('Back') : __('Cancel')}
                        </Button>
                        <Button
                            type="submit"
                            disabled={
                                isSubmitting ||
                                !isValid ||
                                (isCountingStep &&
                                    !isCountingValid(resolvedCounting))
                            }
                        >
                            {submitLabel()}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
