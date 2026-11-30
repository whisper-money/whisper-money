import { index as transactionsIndex } from '@/actions/App/Http/Controllers/TransactionController';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import { type IsolatedCategoryComparison } from '@/hooks/use-cashflow-comparison';
import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import {
    comparisonPhrases,
    type DateRange,
    percentChange,
    rangeQuery,
} from '@/lib/cashflow-view';
import { __ } from '@/utils/i18n';
import { formatPercent } from '@/utils/percent';
import { Link } from '@inertiajs/react';
import { Crosshair, X } from 'lucide-react';

interface IsolatedCategoryAnswerProps {
    comparison: IsolatedCategoryComparison | null;
    loading: boolean;
    hasError: boolean;
    range: DateRange;
    /** How the page names the range ("October 2026"). */
    rangeLabel: string;
    currency: string;
    onClear: () => void;
}

/**
 * The question the isolated category answers, in one line: "Restaurants:
 * $1,284 in these 3 months, $322 more than the 3 months before (+33%). 41
 * transactions." with the way to those transactions.
 */
export function IsolatedCategoryAnswer({
    comparison,
    loading,
    hasError,
    range,
    rangeLabel,
    currency,
    onClear,
}: IsolatedCategoryAnswerProps) {
    const sentence = useAnswerSentence(comparison, range, rangeLabel, currency);

    return (
        <Alert data-testid="isolated-category-answer">
            <Crosshair />
            <AlertDescription className="flex flex-col gap-1 pr-8 text-foreground sm:flex-row sm:flex-wrap sm:items-center sm:gap-x-3">
                {loading ? (
                    <Skeleton className="h-4 w-72" />
                ) : hasError || !comparison ? (
                    <span>
                        {__(
                            'We could not load these figures. Try again in a moment.',
                        )}
                    </span>
                ) : (
                    <>
                        <span className="min-w-0 flex-1">
                            <span className="font-semibold">
                                {comparison.name}:
                            </span>{' '}
                            {sentence}
                        </span>
                        {comparison.transactions_count > 0 && (
                            <Link
                                href={
                                    transactionsIndex({
                                        query: {
                                            category_ids:
                                                comparison.category_id,
                                            date_from: rangeQuery(range).from,
                                            date_to: rangeQuery(range).to,
                                        },
                                    }).url
                                }
                                className="font-medium whitespace-nowrap underline underline-offset-4"
                            >
                                {comparison.transactions_count === 1
                                    ? __('See the transaction')
                                    : __('See the :count transactions', {
                                          count: comparison.transactions_count,
                                      })}
                            </Link>
                        )}
                    </>
                )}
                <Button
                    variant="ghost"
                    size="icon"
                    className="absolute top-2 right-2 size-7"
                    onClick={onClear}
                    aria-label={__('Show all categories')}
                >
                    <X className="size-4" />
                </Button>
            </AlertDescription>
        </Alert>
    );
}

function useAnswerSentence(
    comparison: IsolatedCategoryComparison | null,
    range: DateRange,
    rangeLabel: string,
    currency: string,
): string {
    const { formatAmount } = useFormatAmount();
    const locale = useLocale();

    if (!comparison) {
        return '';
    }

    const { amount, previous_amount: previous } = comparison;
    const money = (value: number) =>
        formatAmount(value, currency, { fractionDigits: 0 });
    const phrases = comparisonPhrases(range, rangeLabel);
    const percent = percentChange(amount, previous);
    const replacements = {
        amount: money(amount),
        period: phrases.current,
        previous: phrases.previous,
        difference: money(Math.abs(amount - previous)),
        percent:
            percent === null
                ? ''
                : formatPercent(percent, locale, {
                      fractionDigits: 0,
                      signed: true,
                  }),
    };

    const comparisonSentence =
        previous === 0
            ? __(':amount :period, none in :previous.', replacements)
            : amount === previous
              ? __(':amount :period, the same as :previous.', replacements)
              : amount > previous
                ? __(
                      ':amount :period, :difference more than :previous (:percent).',
                      replacements,
                  )
                : __(
                      ':amount :period, :difference less than :previous (:percent).',
                      replacements,
                  );

    const count = comparison.transactions_count;
    const countSentence =
        count === 0
            ? ''
            : count === 1
              ? __('One transaction.')
              : __(':count transactions.', { count });

    return [comparisonSentence, countSentence].filter(Boolean).join(' ');
}
