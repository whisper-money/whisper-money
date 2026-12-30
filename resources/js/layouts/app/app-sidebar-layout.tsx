import { AppContent } from '@/components/app-content';
import { AppShell } from '@/components/app-shell';
import { AppSidebar } from '@/components/app-sidebar';
import { AppSidebarHeader } from '@/components/app-sidebar-header';
import { OfflineBanner } from '@/components/offline-banner';
import { BankConnectionIssueBanner } from '@/components/open-banking/bank-connection-issue-banner';
import { SubscriptionPaymentIssueBanner } from '@/components/subscription/payment-issue-banner';
import { TrialEndingBanner } from '@/components/subscription/trial-ending-banner';
import { type BreadcrumbItem } from '@/types';
import { type PropsWithChildren, type ReactNode } from 'react';

export default function AppSidebarLayout({
    children,
    breadcrumbs = [],
    mobileLeading,
}: PropsWithChildren<{
    breadcrumbs?: BreadcrumbItem[];
    mobileLeading?: ReactNode;
}>) {
    return (
        <AppShell variant="sidebar">
            <AppSidebar />
            {/* overflow-x-clip, not hidden: hidden makes <main> a scroll container that never scrolls, and a sticky child (the forecast's simulation bar) then never sticks; min-w-0 keeps the width hidden used to give it. */}
            <AppContent
                variant="sidebar"
                className="pt-safe min-w-0 overflow-x-clip pb-[calc(90px+var(--notice-room))] md:pb-(--notice-room)"
            >
                <AppSidebarHeader
                    breadcrumbs={breadcrumbs}
                    mobileLeading={mobileLeading}
                />
                <OfflineBanner />
                <SubscriptionPaymentIssueBanner />
                <BankConnectionIssueBanner />
                <TrialEndingBanner />
                <div
                    className="mx-auto flex w-full max-w-page flex-1 flex-col"
                    data-testid="page-content"
                >
                    {children}
                </div>
            </AppContent>
        </AppShell>
    );
}
