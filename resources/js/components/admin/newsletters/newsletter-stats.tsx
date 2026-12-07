import HeadingSmall from '@/components/heading-small';
import { Card, CardContent } from '@/components/ui/card';
import {
    StatTile,
    StatTileDescription,
    StatTileLabel,
    StatTileValue,
} from '@/components/ui/stat-tile';
import {
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
} from '@/components/ui/table';
import { useLocale } from '@/hooks/use-locale';
import { __ } from '@/utils/i18n';
import { formatPercent } from './format';
import {
    NEWSLETTER_LOCALES,
    type NewsletterStatsBreakdown,
    type NewsletterStats as Stats,
} from './types';

type Metric = {
    label: string;
    value: (breakdown: NewsletterStatsBreakdown) => string;
};

function useMetrics(): Metric[] {
    const locale = useLocale();
    const count =
        (key: keyof NewsletterStatsBreakdown) =>
        (b: NewsletterStatsBreakdown) =>
            (b[key] ?? 0).toLocaleString(locale);

    return [
        { label: __('Recipients'), value: count('recipients') },
        { label: __('Queued'), value: count('queued') },
        { label: __('Sending'), value: count('sending') },
        { label: __('Sent'), value: count('sent') },
        { label: __('Skipped'), value: count('skipped') },
        { label: __('Failed'), value: count('failed') },
        { label: __('Unique opens (estimated)'), value: count('opened') },
        {
            label: __('Open rate (estimated)'),
            value: (b) =>
                b.open_rate === null ? '—' : formatPercent(b.open_rate, locale),
        },
        { label: __('Bounced'), value: count('bounced') },
        { label: __('Unsubscribed'), value: count('unsubscribed') },
    ];
}

/** The headline figures, over both languages. */
function TotalTiles({ total }: { total: NewsletterStatsBreakdown }) {
    const locale = useLocale();

    return (
        <dl className="grid grid-cols-2 gap-4 sm:grid-cols-4">
            <StatTile variant="muted">
                <StatTileLabel asChild>
                    <dt>{__('Sent')}</dt>
                </StatTileLabel>
                <StatTileValue asChild>
                    <dd>{total.sent.toLocaleString(locale)}</dd>
                </StatTileValue>
                <StatTileDescription>
                    {__('of :count recipients', {
                        count: total.recipients.toLocaleString(locale),
                    })}
                </StatTileDescription>
            </StatTile>
            <StatTile variant="muted">
                <StatTileLabel asChild>
                    <dt>{__('Open rate (estimated)')}</dt>
                </StatTileLabel>
                <StatTileValue asChild>
                    <dd>
                        {total.open_rate === null
                            ? '—'
                            : formatPercent(total.open_rate, locale)}
                    </dd>
                </StatTileValue>
                <StatTileDescription>
                    {__(':count unique opens (estimated)', {
                        count: total.opened.toLocaleString(locale),
                    })}
                </StatTileDescription>
            </StatTile>
            <StatTile variant="muted">
                <StatTileLabel asChild>
                    <dt>{__('Bounced')}</dt>
                </StatTileLabel>
                <StatTileValue asChild>
                    <dd>{total.bounced.toLocaleString(locale)}</dd>
                </StatTileValue>
            </StatTile>
            <StatTile variant="muted">
                <StatTileLabel asChild>
                    <dt>{__('Unsubscribed')}</dt>
                </StatTileLabel>
                <StatTileValue asChild>
                    <dd>{total.unsubscribed.toLocaleString(locale)}</dd>
                </StatTileValue>
            </StatTile>
        </dl>
    );
}

/**
 * How a newsletter's copies did, overall and per language. `sent` on the
 * newsletter only means every copy was queued: the per-status rows show how
 * far the queue has got.
 */
export function NewsletterStatsCard({ stats }: { stats: Stats }) {
    const metrics = useMetrics();
    const columns = [
        { key: 'total', label: __('Total') },
        ...NEWSLETTER_LOCALES.map((locale) => ({
            key: locale,
            label: locale.toUpperCase(),
        })),
    ] as const;

    return (
        <section className="flex flex-col gap-4">
            <HeadingSmall
                title={__('Results')}
                description={__(
                    "Opens are estimates: Apple Mail privacy protection and Gmail's image proxy load emails nobody read, and readers who block images never count.",
                )}
            />

            <TotalTiles total={stats.total} />

            <Card size="flush">
                <CardContent className="overflow-x-auto">
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{__('Metric')}</TableHead>
                                {columns.map((column) => (
                                    <TableHead
                                        key={column.key}
                                        className="text-right"
                                    >
                                        {column.label}
                                    </TableHead>
                                ))}
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {metrics.map((metric) => (
                                <TableRow key={metric.label}>
                                    <TableCell className="text-muted-foreground">
                                        {metric.label}
                                    </TableCell>
                                    {columns.map((column) => (
                                        <TableCell
                                            key={column.key}
                                            className="text-right tabular-nums"
                                        >
                                            {metric.value(stats[column.key])}
                                        </TableCell>
                                    ))}
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                </CardContent>
            </Card>
        </section>
    );
}
