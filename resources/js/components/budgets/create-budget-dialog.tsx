import { store } from '@/actions/App/Http/Controllers/BudgetController';
import { BudgetExpenseTypeField } from '@/components/budgets/budget-expense-type-field';
import { CreatePlaceholderCard } from '@/components/shared/create-placeholder-card';
import { LabelIcon } from '@/components/shared/label-icon';
import { AmountInput } from '@/components/ui/amount-input';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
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
import { MultiSelect } from '@/components/ui/multi-select';
import {
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@/components/ui/select';
import { useControllableOpen } from '@/hooks/use-controllable-open';
import { buildCategoryTree, flattenCategoryTree } from '@/lib/category-tree';
import * as Icons from '@/lib/lucide-icons';
import { cn } from '@/lib/utils';
import { SharedData } from '@/types';
import {
    BUDGET_PERIOD_TYPES,
    BudgetExpenseType,
    BudgetPeriodType,
    DEFAULT_BUDGET_EXPENSE_TYPE,
    getBudgetPeriodTypeLabel,
    getRolloverTypeLabel,
    periodTypeHasStartDay,
    ROLLOVER_TYPES,
    RolloverType,
} from '@/types/budget';
import { Category, getCategoryColorClasses } from '@/types/category';
import { assignableLabels, getLabelColorClasses, Label } from '@/types/label';
import { __ } from '@/utils/i18n';
import { router, usePage } from '@inertiajs/react';
import React, { useState } from 'react';

interface Props {
    className?: string;
    currencyCode?: string;
    trigger?: React.ReactNode;
    open?: boolean;
    onOpenChange?: (open: boolean) => void;
}

export function CreateBudgetDialog({
    className = '',
    currencyCode = 'USD',
    trigger,
    open,
    onOpenChange,
}: Props) {
    const page = usePage<SharedData>();
    const {
        open: dialogOpen,
        setOpen,
        isControlled,
    } = useControllableOpen({ open, onOpenChange });
    const [name, setName] = useState('');
    const [periodType, setPeriodType] = useState<BudgetPeriodType>('monthly');
    const [periodStartDay, setPeriodStartDay] = useState<number>(1);
    const [selectedCategoryIds, setSelectedCategoryIds] = useState<string[]>(
        [],
    );
    const [selectedLabelIds, setSelectedLabelIds] = useState<string[]>([]);
    const [allocatedAmount, setAllocatedAmount] = useState<number>(0);
    const [rolloverType, setRolloverType] =
        useState<RolloverType>('carry_over');
    const [expenseType, setExpenseType] = useState<BudgetExpenseType>(
        DEFAULT_BUDGET_EXPENSE_TYPE,
    );
    const [isCatchAll, setIsCatchAll] = useState(false);
    const [isSubmitting, setIsSubmitting] = useState(false);
    const [errors, setErrors] = useState<Record<string, string>>({});

    const allCategories = (page.props.categories as Category[]) || [];
    const allLabels = (page.props.labels as Label[]) || [];

    const handleSubmit = (e: React.FormEvent) => {
        e.preventDefault();
        setErrors({});

        const newErrors: Record<string, string> = {};

        if (
            !isCatchAll &&
            selectedCategoryIds.length === 0 &&
            selectedLabelIds.length === 0
        ) {
            newErrors.selection = __(
                'You must select at least one category or label.',
            );
        }

        if (Object.keys(newErrors).length > 0) {
            setErrors(newErrors);
            return;
        }

        setIsSubmitting(true);

        router.post(
            store().url,
            {
                name,
                period_type: periodType,
                period_start_day: periodTypeHasStartDay(periodType)
                    ? periodStartDay
                    : 1,
                category_ids: isCatchAll ? [] : selectedCategoryIds,
                label_ids: isCatchAll ? [] : selectedLabelIds,
                rollover_type: rolloverType,
                expense_type: expenseType,
                allocated_amount: allocatedAmount,
                is_catch_all: isCatchAll,
            },
            {
                onSuccess: () => {
                    setOpen(false);
                    setName('');
                    setPeriodType('monthly');
                    setPeriodStartDay(1);
                    setSelectedCategoryIds([]);
                    setSelectedLabelIds([]);
                    setAllocatedAmount(0);
                    setRolloverType('carry_over');
                    setExpenseType(DEFAULT_BUDGET_EXPENSE_TYPE);
                    setIsCatchAll(false);
                    setErrors({});
                },
                onError: (errors) => {
                    setErrors(errors as Record<string, string>);
                },
                onFinish: () => setIsSubmitting(false),
            },
        );
    };

    return (
        <Dialog open={dialogOpen} onOpenChange={setOpen}>
            {trigger !== undefined ? (
                <DialogTrigger asChild>{trigger}</DialogTrigger>
            ) : isControlled ? null : (
                <DialogTrigger asChild>
                    <CreatePlaceholderCard className={className}>
                        {__('Create Budget')}
                    </CreatePlaceholderCard>
                </DialogTrigger>
            )}
            <DialogContent className="max-h-[90vh] overflow-y-auto sm:max-w-[600px]">
                <form onSubmit={handleSubmit}>
                    <DialogHeader>
                        <DialogTitle>{__('Create Budget')}</DialogTitle>
                        <DialogDescription>
                            {__(
                                'Set up a spending limit across one or more categories or labels.',
                            )}
                        </DialogDescription>
                    </DialogHeader>

                    <div className="space-y-6 py-4">
                        <div className="space-y-2">
                            <UILabel htmlFor="name">
                                {__('Budget Name')}
                            </UILabel>
                            <Input
                                id="name"
                                value={name}
                                onChange={(e) => setName(e.target.value)}
                                placeholder={__('e.g., Padel Budget')}
                                required
                            />
                        </div>

                        <div className="space-y-2">
                            <UILabel htmlFor="period-type">
                                {__('Period Type')}
                            </UILabel>
                            <Select
                                value={periodType}
                                onValueChange={(value) => {
                                    setPeriodType(value as BudgetPeriodType);
                                    setPeriodStartDay(1);
                                }}
                            >
                                <SelectTrigger id="period-type">
                                    <SelectValue />
                                </SelectTrigger>
                                <SelectContent>
                                    {BUDGET_PERIOD_TYPES.map((type) => (
                                        <SelectItem key={type} value={type}>
                                            {getBudgetPeriodTypeLabel(type)}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                        </div>

                        {periodTypeHasStartDay(periodType) && (
                            <div className="space-y-2">
                                <UILabel htmlFor="period-start-day">
                                    {periodType === 'monthly'
                                        ? __('Start Day of Month')
                                        : __('Start Day')}
                                </UILabel>
                                <Input
                                    id="period-start-day"
                                    type="number"
                                    min={periodType === 'monthly' ? '1' : '0'}
                                    max={periodType === 'monthly' ? '31' : '6'}
                                    value={periodStartDay}
                                    onChange={(e) =>
                                        setPeriodStartDay(
                                            parseInt(e.target.value),
                                        )
                                    }
                                />

                                <p className="text-sm text-muted-foreground">
                                    {periodType === 'monthly'
                                        ? __(
                                              'Day of the month when the period starts (1-31)',
                                          )
                                        : __(
                                              'Day of week (0=Sunday, 6=Saturday)',
                                          )}
                                </p>
                            </div>
                        )}

                        <div className="space-y-4">
                            <div className="flex items-start gap-3 rounded-md border p-2">
                                <Checkbox
                                    id="is-catch-all"
                                    checked={isCatchAll}
                                    onCheckedChange={(checked) =>
                                        setIsCatchAll(checked === true)
                                    }
                                    className="mt-0.5"
                                />
                                <div className="-mt-1 space-y-1">
                                    <UILabel
                                        htmlFor="is-catch-all"
                                        className="cursor-pointer font-normal"
                                    >
                                        {__('Catch-all budget')}
                                    </UILabel>
                                    <p className="text-sm text-muted-foreground">
                                        {__(
                                            'Automatically track every expense that no other budget covers. You can only have one.',
                                        )}
                                    </p>
                                </div>
                            </div>

                            {errors.is_catch_all && (
                                <div className="rounded-md bg-destructive/10 p-3 text-sm text-destructive">
                                    {errors.is_catch_all}
                                </div>
                            )}

                            {!isCatchAll && (
                                <>
                                    {errors.selection && (
                                        <div className="rounded-md bg-destructive/10 p-3 text-sm text-destructive">
                                            {errors.selection}
                                        </div>
                                    )}

                                    <div className="space-y-2">
                                        <UILabel htmlFor="categories">
                                            {__('Categories')}
                                        </UILabel>
                                        <MultiSelect
                                            id="categories"
                                            options={flattenCategoryTree(
                                                buildCategoryTree(
                                                    allCategories,
                                                ),
                                            ).map((category) => {
                                                const colorClasses =
                                                    getCategoryColorClasses(
                                                        category.color,
                                                    );
                                                const IconComponent = Icons[
                                                    category.icon as keyof typeof Icons
                                                ] as
                                                    | Icons.LucideIcon
                                                    | undefined;

                                                return {
                                                    value: category.id,
                                                    label: category.name,
                                                    depth: category.depth,
                                                    parentValue:
                                                        category.parent_id,
                                                    icon: IconComponent ? (
                                                        <IconComponent className="h-3 w-3 opacity-80" />
                                                    ) : undefined,
                                                    badgeClassName: cn(
                                                        colorClasses.bg,
                                                        colorClasses.text,
                                                    ),
                                                };
                                            })}
                                            selected={selectedCategoryIds}
                                            onChange={setSelectedCategoryIds}
                                            placeholder={__(
                                                'Select categories',
                                            )}
                                            searchPlaceholder={__(
                                                'Search categories…',
                                            )}
                                            emptyText={__(
                                                'No categories found.',
                                            )}
                                        />
                                    </div>

                                    <div className="space-y-2">
                                        <UILabel htmlFor="labels">
                                            {__('Labels')}
                                        </UILabel>
                                        <MultiSelect
                                            id="labels"
                                            options={assignableLabels(
                                                allLabels,
                                            ).map((label) => {
                                                const colorClasses =
                                                    getLabelColorClasses(
                                                        label.color,
                                                    );

                                                return {
                                                    value: label.id,
                                                    label: label.name,
                                                    icon: (
                                                        <LabelIcon
                                                            label={label}
                                                            className="h-3 w-3 opacity-80"
                                                        />
                                                    ),
                                                    badgeClassName: cn(
                                                        colorClasses.bg,
                                                        colorClasses.text,
                                                    ),
                                                };
                                            })}
                                            selected={selectedLabelIds}
                                            onChange={setSelectedLabelIds}
                                            placeholder={__('Select labels')}
                                            searchPlaceholder={__(
                                                'Search labels…',
                                            )}
                                            emptyText={__('No labels found.')}
                                        />
                                        <p className="text-sm text-muted-foreground">
                                            {__(
                                                'Select at least one category or label to track.',
                                            )}
                                        </p>
                                    </div>

                                    <BudgetExpenseTypeField
                                        value={expenseType}
                                        onChange={setExpenseType}
                                    />
                                </>
                            )}

                            <div className="space-y-2">
                                <UILabel htmlFor="allocated-amount">
                                    {__('Allocated Amount')}
                                </UILabel>
                                <AmountInput
                                    id="allocated-amount"
                                    value={allocatedAmount}
                                    onChange={setAllocatedAmount}
                                    currencyCode={currencyCode}
                                    required
                                />

                                <p className="text-sm text-muted-foreground">
                                    {__(
                                        'How much do you want to budget per period?',
                                    )}
                                </p>
                            </div>

                            <div className="space-y-2">
                                <UILabel htmlFor="rollover">
                                    {__('Rollover Type')}
                                </UILabel>
                                <Select
                                    value={rolloverType}
                                    onValueChange={(value) =>
                                        setRolloverType(value as RolloverType)
                                    }
                                >
                                    <SelectTrigger id="rollover">
                                        <SelectValue />
                                    </SelectTrigger>
                                    <SelectContent>
                                        {ROLLOVER_TYPES.map((type) => (
                                            <SelectItem key={type} value={type}>
                                                {getRolloverTypeLabel(type)}
                                            </SelectItem>
                                        ))}
                                    </SelectContent>
                                </Select>
                                <p className="text-sm text-muted-foreground">
                                    {rolloverType === 'carry_over'
                                        ? __(
                                              'Unused budget will carry over to the next period.',
                                          )
                                        : __(
                                              'Budget resets to zero at the start of each period.',
                                          )}
                                </p>
                            </div>
                        </div>
                    </div>

                    <DialogFooter>
                        <Button
                            type="button"
                            variant="outline"
                            onClick={() => setOpen(false)}
                        >
                            {__('Cancel')}
                        </Button>
                        <Button
                            type="submit"
                            disabled={
                                isSubmitting ||
                                !name ||
                                (!isCatchAll &&
                                    selectedCategoryIds.length === 0 &&
                                    selectedLabelIds.length === 0) ||
                                allocatedAmount <= 0
                            }
                        >
                            {isSubmitting
                                ? __('Creating...')
                                : __('Create Budget')}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}
