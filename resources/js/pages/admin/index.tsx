import { index as integrationRequestsIndex } from '@/actions/App/Http/Controllers/Admin/IntegrationRequestController';
import { index as usersIndex } from '@/actions/App/Http/Controllers/Admin/UserController';
import { index } from '@/actions/App/Http/Controllers/AdminController';
import {
    IntegrationRequestList,
    type AdminIntegrationRequest,
} from '@/components/admin/integration-request-list';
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
    integrationRequests: AdminIntegrationRequest[];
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
        <section className="space-y-4">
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
}: {
    requests: AdminIntegrationRequest[];
}) {
    return (
        <section className="space-y-4">
            <SectionHeading
                title={__('Integration requests')}
                description={__('Pending review: :count', {
                    count: requests.length,
                })}
                href={integrationRequestsIndex().url}
            />

            <IntegrationRequestList requests={requests} />
        </section>
    );
}

/**
 * The admin landing page: sign-ups, the newest users and the integration
 * requests waiting for review. Commands and newsletters have their own pages.
 */
export default function Admin({
    signupChart,
    latestUsers,
    userCount,
    integrationRequests,
}: Props) {
    return (
        <AppLayout breadcrumbs={breadcrumbs}>
            <Head title={__('Admin')} />

            <AdminLayout title={__('Overview')}>
                <SignupChart chart={signupChart} />
                <LatestUsers users={latestUsers} total={userCount} />
                <PendingIntegrationRequests requests={integrationRequests} />
            </AdminLayout>
        </AppLayout>
    );
}
