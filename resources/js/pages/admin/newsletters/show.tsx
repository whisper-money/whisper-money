import {
    index as newslettersIndex,
    show,
} from '@/actions/App/Http/Controllers/Admin/NewsletterController';
import { unschedule } from '@/actions/App/Http/Controllers/Admin/NewsletterDeliveryController';
import { index } from '@/actions/App/Http/Controllers/AdminController';
import { formatInTimeZone } from '@/components/admin/newsletters/format';
import { LocaleTabs } from '@/components/admin/newsletters/locale-tabs';
import { NewsletterPreview } from '@/components/admin/newsletters/newsletter-preview';
import { NewsletterStatsCard } from '@/components/admin/newsletters/newsletter-stats';
import { NewsletterStatusBadge } from '@/components/admin/newsletters/newsletter-status-badge';
import { toastFlash } from '@/components/admin/newsletters/toast-flash';
import {
    type NewsletterDetail,
    type NewsletterLocale,
    type NewsletterPreviews,
    type NewsletterStats,
} from '@/components/admin/newsletters/types';
import HeadingSmall from '@/components/heading-small';
import { PageHeader } from '@/components/page-header';
import { Button } from '@/components/ui/button';
import { segmentedPanelProps } from '@/components/ui/segmented-tabs';
import { Spinner } from '@/components/ui/spinner';
import { useLocale } from '@/hooks/use-locale';
import AppLayout from '@/layouts/app-layout';
import { type BreadcrumbItem } from '@/types';
import { __ } from '@/utils/i18n';
import { Head, router, usePoll } from '@inertiajs/react';
import { Undo2 } from 'lucide-react';
import { useEffect, useState } from 'react';

interface Props {
    newsletter: NewsletterDetail;
    previews: NewsletterPreviews;
    stats: NewsletterStats | null;
    timezone: string;
}

/** How often the page refreshes while copies are still on their way. */
const POLL_MS = 10_000;

/** "Scheduled for …", "Sent …": the line under the title. */
function useTimingLine(newsletter: NewsletterDetail, timeZone: string): string {
    const locale = useLocale();
    const at = (iso: string) =>
        `${formatInTimeZone(iso, timeZone, locale)} (${timeZone})`;

    if (newsletter.status === 'scheduled' && newsletter.scheduled_at) {
        return __('Scheduled for :at', { at: at(newsletter.scheduled_at) });
    }

    if (newsletter.status === 'sent' && newsletter.sent_at) {
        return __('Queued for everyone on :at', { at: at(newsletter.sent_at) });
    }

    return __('Being handed to the queue…');
}

function UnscheduleButton({ newsletterId }: { newsletterId: string }) {
    const [busy, setBusy] = useState(false);

    return (
        <Button
            variant="outline"
            disabled={busy}
            onClick={() =>
                router.visit(unschedule(newsletterId), {
                    preserveScroll: true,
                    onStart: () => setBusy(true),
                    onFinish: () => setBusy(false),
                    onSuccess: toastFlash,
                })
            }
        >
            {busy ? <Spinner /> : <Undo2 />}
            {__('Unschedule')}
        </Button>
    );
}

/**
 * A newsletter that is no longer a draft: read-only. A scheduled one can go
 * back to draft; one going out or sent shows how it did.
 */
export default function NewsletterShow({
    newsletter,
    previews,
    stats,
    timezone,
}: Props) {
    const [locale, setLocale] = useState<NewsletterLocale>('es');
    const timing = useTimingLine(newsletter, timezone);
    const inFlight =
        newsletter.status === 'sending' ||
        (stats !== null && stats.total.queued + stats.total.sending > 0);

    const { start, stop } = usePoll(
        POLL_MS,
        { only: ['newsletter', 'stats'] },
        { autoStart: false },
    );

    useEffect(() => {
        if (inFlight) {
            start();
        } else {
            stop();
        }
    }, [inFlight, start, stop]);

    const breadcrumbs: BreadcrumbItem[] = [
        { title: 'Admin', href: index().url },
        { title: __('Newsletters'), href: newslettersIndex().url },
        { title: newsletter.subject_es, href: show(newsletter.id).url },
    ];

    return (
        <AppLayout breadcrumbs={breadcrumbs}>
            <Head title={newsletter.subject_es} />

            <div className="flex flex-col gap-8 p-6">
                <PageHeader
                    title={newsletter.subject_es}
                    description={
                        <span className="flex flex-wrap items-center gap-2">
                            <NewsletterStatusBadge status={newsletter.status} />
                            {timing}
                        </span>
                    }
                    actions={
                        newsletter.status === 'scheduled' && (
                            <UnscheduleButton newsletterId={newsletter.id} />
                        )
                    }
                />

                {stats && <NewsletterStatsCard stats={stats} />}

                <section className="flex flex-col gap-4">
                    <HeadingSmall
                        title={__('Content')}
                        description={__('From :sender', {
                            sender: newsletter.sender_label,
                        })}
                    />
                    <LocaleTabs
                        idPrefix="newsletter-preview"
                        value={locale}
                        onValueChange={setLocale}
                    />
                    <div
                        {...segmentedPanelProps('newsletter-preview', locale)}
                        className="outline-none"
                    >
                        <NewsletterPreview html={previews[locale]} />
                    </div>
                </section>
            </div>
        </AppLayout>
    );
}
