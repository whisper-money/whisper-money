import { useFormatAmount } from '@/hooks/use-format-amount';
import { useLocale } from '@/hooks/use-locale';
import { categoryChartColor } from '@/lib/chart-colors';
import { cn } from '@/lib/utils';
import { type SpendingRise } from '@/types/dashboard';
import { formatDate, formatMonthName } from '@/utils/date';
import { __ } from '@/utils/i18n';

/** What the notice suggests asking: about the finding, or in general. */
export function sampleQuestions(finding: SpendingRise | null): string[] {
    return finding
        ? [
              __('Why am I spending more on :category?', {
                  category: finding.category.name,
              }),
              __('Which subscriptions could I cancel?'),
              __('Create a monthly budget for :category', {
                  category: finding.category.name,
              }),
          ]
        : [
              __('Which subscriptions could I cancel?'),
              __('What did I spend the most on last month?'),
              __('Create a monthly budget for eating out'),
          ];
}

/**
 * The question the user could ask, and under it what we already know: their
 * own figures. With no finding there is only the question, never an answer
 * we would have to make up.
 */
export function SampleChat({
    finding,
    className,
}: {
    finding: SpendingRise | null;
    className?: string;
}) {
    const [question, ...others] = sampleQuestions(finding);
    const questions = finding ? [question] : [question, ...others];

    return (
        <div
            className={cn(
                'min-w-0 flex-col justify-center gap-2.5 rounded-xl bg-muted p-4 text-sm',
                className,
            )}
        >
            {questions.map((text) => (
                <p
                    key={text}
                    className="max-w-[90%] self-end rounded-2xl bg-primary px-3.5 py-2 break-words text-primary-foreground"
                >
                    {text}
                </p>
            ))}
            {finding && <MonthsAnswer finding={finding} />}
        </div>
    );
}

function MonthsAnswer({ finding }: { finding: SpendingRise }) {
    const locale = useLocale();
    const { formatCompactAmount } = useFormatAmount();
    const { months, category, currency_code } = finding;
    const highest = Math.max(...months.map(({ amount }) => amount));

    return (
        <div className="flex flex-col gap-2.5 rounded-2xl bg-background px-3.5 py-3">
            <p>{useAnswer(finding)}</p>
            <div
                role="img"
                aria-label={__(
                    'Monthly spending on :category, from :first to :last',
                    {
                        category: category.name,
                        first: formatMonthName(months[0].month, locale),
                        last: formatMonthName(
                            months[months.length - 1].month,
                            locale,
                        ),
                    },
                )}
                className="flex items-end gap-2 text-xs text-muted-foreground"
            >
                {months.map(({ month, amount }, index) => {
                    const isCurrent = index === months.length - 1;

                    return (
                        <div
                            key={month}
                            className={cn(
                                'flex min-w-0 flex-1 flex-col items-center gap-1',
                                isCurrent && 'text-foreground',
                            )}
                        >
                            <span className="whitespace-nowrap tabular-nums">
                                {formatCompactAmount(amount, currency_code)}
                            </span>
                            <div className="flex h-13 w-full items-end">
                                <div
                                    className="min-h-px w-full rounded bg-muted-foreground/30"
                                    style={{
                                        height: `${(Math.max(0, amount) / highest) * 100}%`,
                                        ...(isCurrent && {
                                            backgroundColor: categoryChartColor(
                                                category.color,
                                                0,
                                            ),
                                        }),
                                    }}
                                />
                            </div>
                            <span>
                                {formatDate(`${month}-01`, 'MMM', locale)}
                            </span>
                        </div>
                    );
                })}
            </div>
        </div>
    );
}

/**
 * The month so far, and the months it already beats when there are several.
 * It names those and never `highest_since` itself: that month may have been
 * higher or lower, and "since July" would read as July being just as high.
 */
function useAnswer({
    months,
    currency_code,
    highest_since,
}: SpendingRise): string {
    const locale = useLocale();
    const { formatAmount } = useFormatAmount();
    const current = months[months.length - 1];
    const spent = {
        month: formatMonthName(current.month, locale),
        amount: formatAmount(current.amount, currency_code, {
            fractionDigits: 0,
        }),
    };
    const beaten =
        highest_since === null
            ? []
            : months.slice(0, -1).filter(({ month }) => month > highest_since);

    if (beaten.length < 2) {
        return __("You've spent :amount so far in :month.", spent);
    }

    return __(
        "You've already spent :amount in :month, more than in any month from :first to :last.",
        {
            ...spent,
            first: formatMonthName(beaten[0].month, locale),
            last: formatMonthName(beaten[beaten.length - 1].month, locale),
        },
    );
}
