import { CustomRangePicker } from '@/components/cashflow/custom-range-picker';
import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import { useLocale } from '@/hooks/use-locale';
import {
    type CashflowPeriodType,
    type DateRange,
    stepRange,
} from '@/lib/cashflow-view';
import { type PeriodType } from '@/lib/period-param';
import { periodLabel } from '@/lib/transaction-period';
import { cn } from '@/lib/utils';
import { formatDate, formatMonthYear } from '@/utils/date';
import { __ } from '@/utils/i18n';
import {
    addMonths,
    addQuarters,
    addYears,
    getQuarter,
    isSameMonth,
    isSameQuarter,
    isSameYear,
    startOfDay,
    startOfMonth,
    startOfQuarter,
    startOfYear,
    subMonths,
    subQuarters,
    subYears,
} from 'date-fns';
import { ChevronLeft, ChevronRight } from 'lucide-react';

interface CalendarPeriodProps {
    periodType: PeriodType;
    onPeriodTypeChange: (periodType: PeriodType) => void;
    customRange?: undefined;
    onCustomRangeChange?: undefined;
}

/** With these, a "Custom" option joins Month, Quarter and Year. */
interface CustomPeriodProps {
    periodType: CashflowPeriodType;
    onPeriodTypeChange: (periodType: CashflowPeriodType) => void;
    /** The free range on screen while `periodType` is `custom`. */
    customRange: DateRange;
    onCustomRangeChange: (range: DateRange) => void;
}

type PeriodNavigationProps = {
    currentDate: Date;
    onDateChange: (date: Date) => void;
} & (CalendarPeriodProps | CustomPeriodProps);

const periodTypeOptions: Array<{
    value: CashflowPeriodType;
    labelKey: string;
}> = [
    { value: 'month', labelKey: 'Month' },
    { value: 'quarter', labelKey: 'Quarter' },
    { value: 'year', labelKey: 'Year' },
    { value: 'custom', labelKey: 'Custom' },
];

export function PeriodNavigation({
    currentDate,
    periodType,
    onDateChange,
    onPeriodTypeChange,
    customRange,
    onCustomRangeChange,
}: PeriodNavigationProps) {
    const options = onCustomRangeChange
        ? periodTypeOptions
        : periodTypeOptions.filter((option) => option.value !== 'custom');
    // Only the custom shape offers `custom`, so either handler takes what it
    // can be handed.
    const changePeriodType = onPeriodTypeChange as (
        periodType: CashflowPeriodType,
    ) => void;

    return (
        <div className="flex w-full flex-col gap-2 sm:w-auto sm:flex-row sm:items-center">
            <ButtonGroup className="w-full sm:w-fit">
                {options.map((option) => (
                    <Button
                        key={option.value}
                        type="button"
                        variant={
                            periodType === option.value ? 'default' : 'outline'
                        }
                        aria-pressed={periodType === option.value}
                        onClick={() => changePeriodType(option.value)}
                        className={cn(
                            'flex-1 sm:flex-none',
                            periodType === option.value &&
                                'border-primary bg-primary text-primary-foreground',
                        )}
                    >
                        {__(option.labelKey)}
                    </Button>
                ))}
            </ButtonGroup>

            {periodType === 'custom' && customRange && onCustomRangeChange ? (
                <CustomRangeStepper
                    range={customRange}
                    onChange={onCustomRangeChange}
                />
            ) : periodType !== 'custom' ? (
                <CalendarPeriodStepper
                    currentDate={currentDate}
                    periodType={periodType}
                    onDateChange={onDateChange}
                />
            ) : null}
        </div>
    );
}

/** ‹ October 2026 › : the arrows step a calendar period at a time. */
function CalendarPeriodStepper({
    currentDate,
    periodType,
    onDateChange,
}: {
    currentDate: Date;
    periodType: PeriodType;
    onDateChange: (date: Date) => void;
}) {
    const locale = useLocale();
    const now = new Date();
    const isCurrentPeriod = samePeriod(currentDate, now, periodType);

    const handlePreviousPeriod = () => {
        onDateChange(shiftPeriod(currentDate, periodType, -1));
    };

    const handleNextPeriod = () => {
        onDateChange(shiftPeriod(currentDate, periodType, 1));
    };

    const handleCurrentPeriod = () => {
        onDateChange(now);
    };

    return (
        <ButtonGroup className="w-full sm:w-fit">
            <Button
                variant="outline"
                size="icon"
                onClick={handlePreviousPeriod}
                aria-label={__('Previous period')}
            >
                <ChevronLeft className="size-4" />
            </Button>

            <Button
                onClick={handleCurrentPeriod}
                variant="outline"
                className="flex-1 sm:flex-none"
            >
                {formatPeriodLabel(currentDate, periodType, locale)}
            </Button>

            <Button
                variant="outline"
                size="icon"
                onClick={handleNextPeriod}
                disabled={isCurrentPeriod}
                aria-label={__('Next period')}
            >
                <ChevronRight className="size-4" />
            </Button>
        </ButtonGroup>
    );
}

/**
 * ‹ Sep 1 – Nov 30, 2026 › : the arrows move the range by its own length,
 * the label opens the dates to edit it.
 */
function CustomRangeStepper({
    range,
    onChange,
}: {
    range: DateRange;
    onChange: (range: DateRange) => void;
}) {
    const locale = useLocale();
    const step = (direction: -1 | 1) => onChange(stepRange(range, direction));

    return (
        <ButtonGroup className="w-full sm:w-fit">
            <Button
                variant="outline"
                size="icon"
                onClick={() => step(-1)}
                aria-label={__('Previous period')}
            >
                <ChevronLeft className="size-4" />
            </Button>

            <CustomRangePicker
                range={range}
                onChange={onChange}
                label={periodLabel(range.from, range.to, locale)}
            />

            <Button
                variant="outline"
                size="icon"
                onClick={() => step(1)}
                disabled={range.to >= startOfDay(new Date())}
                aria-label={__('Next period')}
            >
                <ChevronRight className="size-4" />
            </Button>
        </ButtonGroup>
    );
}

function shiftPeriod(date: Date, periodType: PeriodType, amount: 1 | -1): Date {
    if (periodType === 'quarter') {
        const quarterStart = startOfQuarter(date);

        return amount > 0
            ? addQuarters(quarterStart, 1)
            : subQuarters(quarterStart, 1);
    }

    if (periodType === 'year') {
        const yearStart = startOfYear(date);

        return amount > 0 ? addYears(yearStart, 1) : subYears(yearStart, 1);
    }

    const monthStart = startOfMonth(date);

    return amount > 0 ? addMonths(monthStart, 1) : subMonths(monthStart, 1);
}

function samePeriod(left: Date, right: Date, periodType: PeriodType): boolean {
    if (periodType === 'quarter') {
        return isSameQuarter(left, right);
    }

    if (periodType === 'year') {
        return isSameYear(left, right);
    }

    return isSameMonth(left, right);
}

export function formatPeriodLabel(
    date: Date,
    periodType: PeriodType,
    locale: string,
): string {
    if (periodType === 'quarter') {
        return `${__('Q')}${getQuarter(date)} ${formatDate(date, 'yyyy', locale)}`;
    }

    if (periodType === 'year') {
        return formatDate(date, 'yyyy', locale);
    }

    return formatMonthYear(date, locale);
}
