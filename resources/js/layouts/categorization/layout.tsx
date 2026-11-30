import { PageHeader } from '@/components/page-header';
import { cn } from '@/lib/utils';
import {
    getOrganizeNavItems,
    isNavItemActive,
} from '@/providers/menu-item-provider';
import { __ } from '@/utils/i18n';
import { Link, usePage } from '@inertiajs/react';
import { type PropsWithChildren } from 'react';

/**
 * The Categorization hub: categories, labels and rules as tabs of one page,
 * the tabs read from the same navigation item the sidebar nests them under.
 * The pages keep their /settings URLs, so old links and bookmarks still land.
 */
export default function CategorizationLayout({ children }: PropsWithChildren) {
    const url = usePage().url;
    const hub = getOrganizeNavItems().find(
        (item) => item.id === 'categorization',
    );
    const tabs = hub?.children ?? [];

    return (
        <div className="mx-auto flex w-full max-w-page flex-col gap-6 p-4 sm:p-6">
            <PageHeader
                title={__('Categories, labels & rules')}
                description={__(
                    'Categories, labels and the rules that file your transactions',
                )}
            />

            <nav
                aria-label={__('Categories, labels & rules')}
                className="-mt-2 flex gap-1 overflow-x-auto border-b"
                data-testid="categorization-tabs"
            >
                {tabs.map((tab) => {
                    const active = isNavItemActive(url, tab);

                    return (
                        <Link
                            key={tab.id}
                            href={tab.href}
                            prefetch
                            preserveScroll
                            aria-current={active ? 'page' : undefined}
                            className={cn(
                                '-mb-px border-b-2 px-3 py-2 text-sm font-medium whitespace-nowrap transition-colors',
                                active
                                    ? 'border-primary text-foreground'
                                    : 'border-transparent text-muted-foreground hover:text-foreground',
                            )}
                        >
                            {__(tab.title)}
                        </Link>
                    );
                })}
            </nav>

            <section className="max-w-3xl">{children}</section>
        </div>
    );
}
