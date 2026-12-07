import {
    create,
    index as newslettersIndex,
} from '@/actions/App/Http/Controllers/Admin/NewsletterController';
import { index } from '@/actions/App/Http/Controllers/AdminController';
import { NewsletterTable } from '@/components/admin/newsletters/newsletter-table';
import { type AdminNewsletter } from '@/components/admin/newsletters/types';
import { PageHeader } from '@/components/page-header';
import { Button } from '@/components/ui/button';
import AppLayout from '@/layouts/app-layout';
import { type BreadcrumbItem } from '@/types';
import { __ } from '@/utils/i18n';
import { Head, Link } from '@inertiajs/react';
import { Plus } from 'lucide-react';

interface Props {
    newsletters: AdminNewsletter[];
    timezone: string;
}

const breadcrumbs: BreadcrumbItem[] = [
    { title: 'Admin', href: index().url },
    { title: __('Newsletters'), href: newslettersIndex().url },
];

/** Every newsletter, whatever its status, newest first. */
export default function AdminNewsletters({ newsletters, timezone }: Props) {
    return (
        <AppLayout breadcrumbs={breadcrumbs}>
            <Head title={__('Newsletters')} />

            <div className="flex flex-col gap-8 p-6">
                <PageHeader
                    title={__('Newsletters')}
                    description={__(
                        'Sent to everyone who keeps product news on, in Spanish or English.',
                    )}
                    actions={
                        <Button asChild>
                            <Link href={create().url}>
                                <Plus />
                                {__('New newsletter')}
                            </Link>
                        </Button>
                    }
                />

                <section>
                    <NewsletterTable
                        newsletters={newsletters}
                        timeZone={timezone}
                    />
                </section>
            </div>
        </AppLayout>
    );
}
