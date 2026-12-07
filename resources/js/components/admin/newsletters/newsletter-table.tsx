import { show } from '@/actions/App/Http/Controllers/Admin/NewsletterController';
import { SettingsTable } from '@/components/shared/settings-table';
import { useLocale } from '@/hooks/use-locale';
import { type AppColumnDef, appTableOptions } from '@/lib/table-features';
import { __ } from '@/utils/i18n';
import { Link } from '@inertiajs/react';
import { useTable } from '@tanstack/react-table';
import { formatInTimeZone, formatPercent } from './format';
import { NewsletterStatusBadge } from './newsletter-status-badge';
import { type AdminNewsletter } from './types';

/** Hidden on a phone, where only the subject and status fit. */
const WIDE_ONLY = 'hidden sm:table-cell';

/** The moment that matters for its status: when it went out, or will. */
function NewsletterDate({
    newsletter,
    timeZone,
}: {
    newsletter: AdminNewsletter;
    timeZone: string;
}) {
    const locale = useLocale();
    const at = newsletter.sent_at ?? newsletter.scheduled_at;

    if (!at) {
        return <span className="text-sm text-muted-foreground">—</span>;
    }

    return (
        <span className="text-sm whitespace-nowrap text-muted-foreground">
            {formatInTimeZone(at, timeZone, locale)}
        </span>
    );
}

/** "1,234 sent · 41% opened", once copies have gone out. */
function NewsletterSummary({ newsletter }: { newsletter: AdminNewsletter }) {
    const locale = useLocale();

    if (newsletter.recipients_count === 0) {
        return <span className="text-sm text-muted-foreground">—</span>;
    }

    const openRate =
        newsletter.sent_count > 0
            ? formatPercent(
                  newsletter.opened_count / newsletter.sent_count,
                  locale,
              )
            : '—';

    return (
        <span className="text-sm whitespace-nowrap text-muted-foreground">
            {__(':sent sent · :rate opened (est.)', {
                sent: newsletter.sent_count.toLocaleString(locale),
                rate: openRate,
            })}
        </span>
    );
}

function columns(timeZone: string): AppColumnDef<AdminNewsletter>[] {
    return [
        {
            id: 'subject',
            header: () => __('Subject'),
            cell: ({ row }) => (
                <Link
                    href={show(row.original.id).url}
                    className="block min-w-0 hover:underline"
                >
                    <div className="truncate font-medium">
                        {row.original.subject_es}
                    </div>
                    <div className="truncate text-xs text-muted-foreground">
                        {row.original.subject_en}
                    </div>
                </Link>
            ),
        },
        {
            id: 'status',
            header: () => __('Status'),
            cell: ({ row }) => (
                <NewsletterStatusBadge status={row.original.status} />
            ),
        },
        {
            id: 'sender',
            header: () => __('Sender'),
            meta: { cellClassName: WIDE_ONLY },
            cell: ({ row }) => (
                <span className="font-mono text-xs text-muted-foreground">
                    {row.original.sender_label}
                </span>
            ),
        },
        {
            id: 'date',
            header: () => __('Scheduled / sent (:zone)', { zone: timeZone }),
            meta: { cellClassName: WIDE_ONLY },
            cell: ({ row }) => (
                <NewsletterDate newsletter={row.original} timeZone={timeZone} />
            ),
        },
        {
            id: 'results',
            header: () => __('Results'),
            meta: { cellClassName: WIDE_ONLY },
            cell: ({ row }) => <NewsletterSummary newsletter={row.original} />,
        },
    ];
}

/** Every newsletter, newest first: what it says, where it is, how it did. */
export function NewsletterTable({
    newsletters,
    timeZone,
}: {
    newsletters: AdminNewsletter[];
    timeZone: string;
}) {
    const table = useTable({
        ...appTableOptions,
        data: newsletters,
        columns: columns(timeZone),
        getRowId: (newsletter) => newsletter.id,
    });

    return (
        <SettingsTable table={table} emptyMessage={__('No newsletters yet.')} />
    );
}
