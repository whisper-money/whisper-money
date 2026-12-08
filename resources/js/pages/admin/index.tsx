import { index as integrationRequestsIndex } from '@/actions/App/Http/Controllers/Admin/IntegrationRequestController';
import { index as usersIndex } from '@/actions/App/Http/Controllers/Admin/UserController';
import { index } from '@/actions/App/Http/Controllers/AdminController';
import {
    IntegrationRequestList,
    type AdminIntegrationRequest,
} from '@/components/admin/integration-request-list';
import {
    OverviewKpis,
    type NextNewsletter,
    type RecentSignups,
} from '@/components/admin/overview-kpis';
import {
    SignupChart,
    type SignupChartData,
} from '@/components/admin/signup-chart';
import { AdminUserTable, type AdminUser } from '@/components/admin/user-table';
import HeadingSmall from '@/components/heading-small';
import { Button } from '@/components/ui/button';
import AdminLayout from '@/layouts/admin/layout';
import AppLayout from '@/layouts/app-layout';
import { type BreadcrumbItem } from '@/types';
import { __ } from '@/utils/i18n';
import { Head, Link } from '@inertiajs/react';
import { ArrowRight } from 'lucide-react';

interface Props {
    signupChart: SignupChartData;
    latestUsers: AdminUser[];
    userCount: number;
    recentSignups: RecentSignups;
    nextNewsletter: NextNewsletter | null;
    integrationRequests: AdminIntegrationRequest[];
    /** Shared on every admin page by EnsureUserIsAdmin. */
    pendingIntegrationRequestCount: number;
}

const breadcrumbs: BreadcrumbItem[] = [{ title: 'Admin', href: index().url }];

/** A section's heading with a "See all" link to its own page. */
function SectionHeading({
    title,
    description,
    href,
}: {
    title: string;
    description: string;
    href: string;
}) {
    return (
        <div className="flex items-center justify-between gap-4">
            <HeadingSmall title={title} description={description} />
            <Button variant="outline" size="sm" className="h-11 sm:h-8" asChild>
                <Link href={href}>
                    {__('See all')}
                    <ArrowRight />
                </Link>
            </Button>
        </div>
    );
}

function LatestUsers({ users, total }: { users: AdminUser[]; total: number }) {
    return (
        <section className="min-w-0 space-y-4">
            <SectionHeading
                title={__('Latest sign-ups')}
                description={__(':count users in total.', {
                    count: total.toLocaleString(),
                })}
                href={usersIndex().url}
            />

            <AdminUserTable users={users} />
        </section>
    );
}

function PendingIntegrationRequests({
    requests,
    total,
}: {
    requests: AdminIntegrationRequest[];
    total: number;
}) {
    return (
        <section className="min-w-0 space-y-4">
            <SectionHeading
                title={__('Pending integration requests')}
                description={__('Pending review: :count', {
                    count: total.toLocaleString(),
                })}
                href={integrationRequestsIndex().url}
            />

            <IntegrationRequestList requests={requests} />
        </section>
    );
}

/**
 * The admin landing page: the headline figures, sign-ups over time, the
 * newest users and the integration requests waiting for review.
 */
export default function Admin({
    signupChart,
    latestUsers,
    userCount,
    recentSignups,
    nextNewsletter,
    integrationRequests,
    pendingIntegrationRequestCount,
}: Props) {
    return (
        <AppLayout breadcrumbs={breadcrumbs}>
            <Head title={__('Admin')} />

            <AdminLayout title={__('Overview')}>
                <OverviewKpis
                    userCount={userCount}
                    recentSignups={recentSignups}
                    pendingIntegrationRequests={pendingIntegrationRequestCount}
                    nextNewsletter={nextNewsletter}
                />
                <SignupChart chart={signupChart} />
                {/* Side by side only when each half still fits its table's
                    compact columns: a container query, since the sidebar and
                    the admin nav take a varying share of the viewport. */}
                <div className="@container">
                    <div className="grid gap-8 @min-[52rem]:grid-cols-2">
                        <LatestUsers users={latestUsers} total={userCount} />
                        <PendingIntegrationRequests
                            requests={integrationRequests}
                            total={pendingIntegrationRequestCount}
                        />
                    </div>
                </div>
            </AdminLayout>
        </AppLayout>
    );
}
