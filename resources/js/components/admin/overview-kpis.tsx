import { index as integrationRequestsIndex } from '@/actions/App/Http/Controllers/Admin/IntegrationRequestController';
import {
    show as newsletterShow,
    index as newslettersIndex,
} from '@/actions/App/Http/Controllers/Admin/NewsletterController';
import { index as usersIndex } from '@/actions/App/Http/Controllers/Admin/UserController';
import { formatInTimeZone } from '@/components/admin/newsletters/format';
import { Card, CardContent } from '@/components/ui/card';
import {
    StatTile,
    StatTileDescription,
    StatTileLabel,
    StatTileValue,
} from '@/components/ui/stat-tile';
import { useLocale } from '@/hooks/use-locale';
import { cn } from '@/lib/utils';
import { __ } from '@/utils/i18n';
import { Link } from '@inertiajs/react';
import { type ReactNode } from 'react';

export type RecentSignups = {
    /** Sign-ups in the last seven days. */
    current: number;
    /** Sign-ups in the seven days before those. */
    previous: number;
};

export type NextNewsletter = {
    id: string;
    subject: string;
    scheduled_at: string;
    /** The zone newsletters are scheduled in. */
    timezone: string;
};

/** One tile of the row; with `href`, the whole card leads to the page behind the figure. */
function KpiCard({ href, children }: { href?: string; children: ReactNode }) {
    const card = (
        <Card
            className={cn(
                'h-full py-4',
                href && 'transition-colors group-hover/kpi:bg-muted/50',
            )}
        >
            <CardContent className="px-4">
                <StatTile>{children}</StatTile>
            </CardContent>
        </Card>
    );

    if (!href) {
        return card;
    }

    return (
        <Link
            href={href}
            className="group/kpi block rounded-xl focus-visible:ring-[3px] focus-visible:ring-ring/50 focus-visible:outline-none"
        >
            {card}
        </Link>
    );
}

/** "+3 vs previous week": favourable in `success`, the rest muted, never red. */
function SignupDelta({ current, previous }: RecentSignups) {
    const locale = useLocale();
    const delta = current - previous;

    if (delta === 0) {
        return <>{__('Same as previous week')}</>;
    }

    const formatted = new Intl.NumberFormat(locale, {
        signDisplay: 'always',
    }).format(delta);

    return (
        <span className={cn(delta > 0 && 'text-success')}>
            {__(':delta vs previous week', { delta: formatted })}
        </span>
    );
}

/**
 * Still scheduled after its time: the scheduler sends due newsletters every
 * minute, so one left behind means the send is stuck.
 */
function isOverdue(newsletter: NextNewsletter): boolean {
    return new Date(newsletter.scheduled_at).getTime() < Date.now();
}

function NextNewsletterTile({
    newsletter,
}: {
    newsletter: NextNewsletter | null;
}) {
    const locale = useLocale();

    if (!newsletter) {
        return (
            <KpiCard href={newslettersIndex().url}>
                <StatTileLabel>{__('Next newsletter')}</StatTileLabel>
                <StatTileValue className="text-muted-foreground">
                    {__('None scheduled')}
                </StatTileValue>
            </KpiCard>
        );
    }

    return (
        <KpiCard href={newsletterShow(newsletter.id).url}>
            <StatTileLabel>{__('Next newsletter')}</StatTileLabel>
            <StatTileValue>
                {formatInTimeZone(
                    newsletter.scheduled_at,
                    newsletter.timezone,
                    locale,
                )}
            </StatTileValue>
            <StatTileDescription
                className="truncate"
                title={newsletter.subject}
            >
                {isOverdue(newsletter) && (
                    <span className="text-warning">{__('Overdue')} · </span>
                )}
                {newsletter.subject}
            </StatTileDescription>
        </KpiCard>
    );
}

/**
 * The admin overview's headline figures: users, this week's sign-ups, the
 * integration requests waiting for review and the next newsletter out.
 */
export function OverviewKpis({
    userCount,
    recentSignups,
    pendingIntegrationRequests,
    nextNewsletter,
}: {
    userCount: number;
    recentSignups: RecentSignups;
    pendingIntegrationRequests: number;
    nextNewsletter: NextNewsletter | null;
}) {
    const locale = useLocale();

    return (
        <div className="@container">
            <div className="grid grid-cols-2 gap-4 @2xl:grid-cols-4">
                <KpiCard href={usersIndex().url}>
                    <StatTileLabel>{__('Users')}</StatTileLabel>
                    <StatTileValue>
                        {userCount.toLocaleString(locale)}
                    </StatTileValue>
                </KpiCard>

                <KpiCard>
                    <StatTileLabel>{__('Sign-ups · 7 days')}</StatTileLabel>
                    <StatTileValue>
                        {recentSignups.current.toLocaleString(locale)}
                    </StatTileValue>
                    <StatTileDescription>
                        <SignupDelta {...recentSignups} />
                    </StatTileDescription>
                </KpiCard>

                <KpiCard href={integrationRequestsIndex().url}>
                    <StatTileLabel>{__('Pending integrations')}</StatTileLabel>
                    <StatTileValue>
                        {pendingIntegrationRequests.toLocaleString(locale)}
                    </StatTileValue>
                </KpiCard>

                <NextNewsletterTile newsletter={nextNewsletter} />
            </div>
        </div>
    );
}
