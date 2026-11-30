import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Label } from '@/components/ui/label';
import {
    Popover,
    PopoverContent,
    PopoverTrigger,
} from '@/components/ui/popover';
import { type DateRange } from '@/lib/cashflow-view';
import { formatLocalDate, toLocalDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { addYears } from 'date-fns';
import { CalendarDays } from 'lucide-react';
import { type FormEvent, useState } from 'react';

/** The longest range the server keeps in the URL (CustomDateRange::MAX_YEARS). */
const MAX_RANGE_YEARS = 10;

function isTooLong(from: string, to: string): boolean {
    return addYears(toLocalDate(from), MAX_RANGE_YEARS) < toLocalDate(to);
}

interface CustomRangePickerProps {
    range: DateRange;
    onChange: (range: DateRange) => void;
    /** How the trigger names the range ("Sep 1, 2026 – Nov 30, 2026"). */
    label: string;
}

/**
 * The custom range's dates, applied together: changing one end on its own
 * would refetch the page for a range the user is still typing.
 */
export function CustomRangePicker({
    range,
    onChange,
    label,
}: CustomRangePickerProps) {
    const [open, setOpen] = useState(false);
    const [from, setFrom] = useState(formatLocalDate(range.from));
    const [to, setTo] = useState(formatLocalDate(range.to));
    const isValid =
        from !== '' && to !== '' && from <= to && !isTooLong(from, to);

    const handleOpenChange = (next: boolean) => {
        if (next) {
            setFrom(formatLocalDate(range.from));
            setTo(formatLocalDate(range.to));
        }

        setOpen(next);
    };

    const handleSubmit = (event: FormEvent) => {
        event.preventDefault();

        if (!isValid) {
            return;
        }

        onChange({ from: toLocalDate(from), to: toLocalDate(to) });
        setOpen(false);
    };

    return (
        <Popover open={open} onOpenChange={handleOpenChange}>
            <PopoverTrigger asChild>
                <Button variant="outline" className="flex-1 sm:flex-none">
                    <CalendarDays className="size-4" />
                    {label}
                </Button>
            </PopoverTrigger>
            <PopoverContent className="w-80" align="end">
                <form onSubmit={handleSubmit} className="flex flex-col gap-3">
                    <div className="grid grid-cols-2 gap-2">
                        <div className="flex flex-col gap-1.5">
                            <Label htmlFor="cashflow-range-from">
                                {__('From')}
                            </Label>
                            <Input
                                id="cashflow-range-from"
                                type="date"
                                value={from}
                                max={to || undefined}
                                onChange={(event) =>
                                    setFrom(event.target.value)
                                }
                            />
                        </div>
                        <div className="flex flex-col gap-1.5">
                            <Label htmlFor="cashflow-range-to">
                                {__('To')}
                            </Label>
                            <Input
                                id="cashflow-range-to"
                                type="date"
                                value={to}
                                min={from || undefined}
                                onChange={(event) => setTo(event.target.value)}
                            />
                        </div>
                    </div>
                    {from !== '' && to !== '' && isTooLong(from, to) && (
                        <p className="text-xs text-muted-foreground">
                            {__('Pick a range of up to :years years.', {
                                years: MAX_RANGE_YEARS,
                            })}
                        </p>
                    )}
                    <Button type="submit" size="sm" disabled={!isValid}>
                        {__('Apply')}
                    </Button>
                </form>
            </PopoverContent>
        </Popover>
    );
}
