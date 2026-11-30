import { StepButton } from '@/components/onboarding/step-button';
import { StepList } from '@/components/onboarding/step-list';
import {
    StepCallout,
    StepEmphasis,
    StepScreen,
} from '@/components/onboarding/step-screen';
import { Button } from '@/components/ui/button';
import {
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
} from '@/components/ui/select';
import { parseDate } from '@/lib/file-parser';
import {
    type ColumnMapping,
    type ColumnOption,
    type DateFormat,
} from '@/types/import';
import { formatDate } from '@/utils/date';
import { __ } from '@/utils/i18n';
import { ChevronRight, Coins } from 'lucide-react';
import { type ReactNode } from 'react';

/** The fields worth a row on a phone. Everything else keeps what was guessed. */
const SHOWN_FIELDS = [
    'transaction_date',
    'description',
    'amount',
    'balance',
] as const;

type ShownField = (typeof SHOWN_FIELDS)[number];

/** Without these three a row is not a movement, so they gate the step. */
const REQUIRED_FIELDS: ShownField[] = [
    'transaction_date',
    'description',
    'amount',
];

function fieldLabel(field: ShownField): string {
    const labels: Record<ShownField, string> = {
        transaction_date: __('Date'),
        description: __('Description'),
        amount: __('Amount'),
        balance: __('Balance'),
    };

    return labels[field];
}

/** Radix needs a non-empty value, and "" is what an unmapped column is. */
const NO_COLUMN = '__none__';

/** A mapping value is one column, or several joined into the description. */
function columnLabel(value: ColumnMapping[ShownField]): string | null {
    if (Array.isArray(value)) {
        return value.length > 0 ? value.join(' + ') : null;
    }

    return value;
}

interface StepImportColumnsProps {
    fileName: string;
    columnOptions: ColumnOption[];
    mapping: ColumnMapping;
    dateFormat: DateFormat;
    locale: string;
    onMappingChange: (field: ShownField, column: string | null) => void;
    onConfirm: () => void;
    onDifferentFile: () => void;
    /** The AI badge or button, shown above the fields. */
    aiDetection?: ReactNode;
    /** The file reads as another currency than the account was given. */
    currencySuggestion?: CurrencySuggestion;
}

export interface CurrencySuggestion {
    accountCurrency: string;
    fileCurrency: string;
    /** The account is being moved over; the columns wait for it. */
    switching: boolean;
    onSwitch: () => void;
}

/**
 * Said before anything is written: a dollar export imported into a euro
 * account reads every amount as euros. Keeping the account's currency is
 * simply carrying on.
 */
function CurrencyNotice({
    accountCurrency,
    fileCurrency,
    switching,
    onSwitch,
}: CurrencySuggestion) {
    return (
        <div className="flex flex-col gap-3">
            <StepCallout icon={Coins}>
                {__(
                    'The amounts in this file look like :file, but the account is in :account.',
                    { file: fileCurrency, account: accountCurrency },
                )}
            </StepCallout>
            <Button
                type="button"
                variant="outline"
                className="self-start"
                disabled={switching}
                onClick={onSwitch}
            >
                {__('Use :currency for this account', {
                    currency: fileCurrency,
                })}
            </Button>
        </div>
    );
}

/**
 * The example cell, as the user would recognise it.
 *
 * A spreadsheet stores a date as the number of days since 1900, and the reader
 * keeps it that way on purpose so a CSV's text dates are not coerced on the way
 * in. That is right for the parser and unreadable on this screen: the column
 * the user is being asked to confirm showed `46243`. The preview two screens
 * later already reads it, so this reads it the same way.
 */
function exampleFor(
    field: ShownField,
    example: string | number | undefined,
    dateFormat: DateFormat,
    locale: string,
): string | undefined {
    if (example === undefined) {
        return undefined;
    }

    if (field !== 'transaction_date') {
        return String(example);
    }

    const serial = Number(example);
    const parsed = Number.isFinite(serial)
        ? parseDate(serial, dateFormat)
        : null;

    return parsed === null
        ? String(example)
        : formatDate(parsed, 'd MMM yyyy', locale);
}

/**
 * The columns we guessed, for the user to disagree with.
 *
 * The screen leads with what was worked out rather than with empty selects:
 * most exports are read correctly, and the ones that are not only need one row
 * changing. That is the whole of the interaction — read four lines, fix none.
 */
export function StepImportColumns({
    fileName,
    columnOptions,
    mapping,
    dateFormat,
    locale,
    onMappingChange,
    onConfirm,
    onDifferentFile,
    aiDetection,
    currencySuggestion,
}: StepImportColumnsProps) {
    const missing = REQUIRED_FIELDS.filter(
        (field) => columnLabel(mapping[field]) === null,
    );

    return (
        <StepScreen
            title={__('Did we read it right?')}
            description={
                <StepEmphasis
                    sentence={__(
                        'We worked out your columns from :file. Change anything that looks off.',
                    )}
                    word={fileName}
                />
            }
            footer={
                <>
                    <StepButton
                        text={__("That's right")}
                        disabled={
                            missing.length > 0 || currencySuggestion?.switching
                        }
                        onClick={onConfirm}
                    />
                    <StepButton
                        text={__('Use a different file')}
                        variant="ghost"
                        onClick={onDifferentFile}
                    />
                </>
            }
        >
            <div className="flex flex-col gap-6">
                {aiDetection}
                {currencySuggestion && (
                    <CurrencyNotice {...currencySuggestion} />
                )}
                <StepList>
                    {SHOWN_FIELDS.map((field) => {
                        const column = columnLabel(mapping[field]);
                        const example = exampleFor(
                            field,
                            columnOptions.find(
                                (option) => option.value === column,
                            )?.examples[0],
                            dateFormat,
                            locale,
                        );

                        return (
                            <Select
                                key={field}
                                value={column ?? NO_COLUMN}
                                onValueChange={(value) =>
                                    onMappingChange(
                                        field,
                                        value === NO_COLUMN ? null : value,
                                    )
                                }
                            >
                                <SelectTrigger
                                    aria-label={fieldLabel(field)}
                                    className="flex h-auto min-h-11 w-full items-center gap-3.5 rounded-sm border-0 py-4 text-left shadow-none focus-visible:ring-[3px] focus-visible:ring-ring/50 [&>svg:last-child]:hidden"
                                >
                                    {/* Divs rather than spans: the shared
                                        trigger line-clamps its direct span
                                        children, which flattens the column and
                                        its example onto one line. */}
                                    <div className="text-base font-medium">
                                        {fieldLabel(field)}
                                    </div>
                                    <div className="flex min-w-0 flex-1 flex-col items-end gap-0.5">
                                        <span className="truncate text-base">
                                            {column ?? __('Not in this file')}
                                        </span>
                                        {example !== undefined && (
                                            <span className="truncate text-sm text-muted-foreground">
                                                {String(example)}
                                            </span>
                                        )}
                                    </div>
                                    <ChevronRight className="size-5 shrink-0 text-muted-foreground/45" />
                                </SelectTrigger>
                                <SelectContent>
                                    <SelectItem value={NO_COLUMN}>
                                        {__('Not in this file')}
                                    </SelectItem>
                                    {columnOptions.map((option) => (
                                        <SelectItem
                                            key={option.value}
                                            value={option.value}
                                        >
                                            {option.label}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                        );
                    })}
                </StepList>

                <StepCallout>
                    {missing.length > 0 ? (
                        __(
                            'Pick the columns still missing above and we can carry on.',
                        )
                    ) : (
                        <StepEmphasis
                            sentence={__(
                                'We got the columns right this time. :next — the layout is remembered for this account.',
                            )}
                            word={__("Next time we won't ask")}
                        />
                    )}
                </StepCallout>
            </div>
        </StepScreen>
    );
}
