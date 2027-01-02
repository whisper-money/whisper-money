import AppLogoIcon from '@/components/app-logo-icon';
import { Button } from '@/components/ui/button';
import {
    EmptyState,
    EmptyStateContent,
    EmptyStateDescription,
    EmptyStateHeader,
    EmptyStateMedia,
    EmptyStateTitle,
} from '@/components/ui/empty-state';
import { isLeavingPage, leavePage, reloadPage } from '@/lib/leave-page';
import { getOfflineStatus } from '@/lib/offline/offline-status';
import { type KeptView } from '@/lib/offline/page-cache';
import { __ } from '@/utils/i18n';
import { Head } from '@inertiajs/react';
import { WifiOff } from 'lucide-react';
import { useEffect } from 'react';

function viewTitle(component: string): string {
    switch (component) {
        case 'cashflow/index':
            return __('Cashflow');
        case 'forecast/index':
            return __('Forecast');
        case 'transactions/index':
            return __('Transactions');
        case 'Accounts/Index':
            return __('Accounts');
        default:
            return __('Dashboard');
    }
}

/**
 * The page of the app shell, which opens when the server is out of reach and the
 * device has no copy of what was asked for: see `openFromDevice()`. It keeps the
 * URL that was asked for, so a reload opens it once the connection is back.
 */
export default function Offline({ views }: { views?: KeptView[] }) {
    useEffect(() => {
        // Back in history to this page, when the one it stood for can be had.
        // Without `views` it is /offline itself, as the server gives it.
        if (views !== undefined && getOfflineStatus().isOnline) {
            reloadPage();
        }

        const openWhenBack = () => {
            // It would take the user back from the view they just chose.
            if (!isLeavingPage()) {
                reloadPage();
            }
        };

        window.addEventListener('online', openWhenBack);

        return () => window.removeEventListener('online', openWhenBack);
    }, [views]);

    const hasViews = views !== undefined && views.length > 0;

    return (
        <main className="flex min-h-svh flex-col items-center justify-center gap-8 bg-background p-6">
            <Head title={__('Offline')} />

            <AppLogoIcon className="size-9 fill-current text-foreground" />

            <EmptyState className="w-full max-w-md">
                <EmptyStateHeader>
                    <EmptyStateMedia>
                        <WifiOff />
                    </EmptyStateMedia>
                    <EmptyStateTitle asChild>
                        <h1>{__('This screen needs a connection')}</h1>
                    </EmptyStateTitle>
                    <EmptyStateDescription>
                        {hasViews
                            ? __(
                                  'There is no copy of it on this device. It will open by itself when the connection is back. Meanwhile, you can look at:',
                              )
                            : __(
                                  'There is no copy of it on this device. It will open by itself when the connection is back.',
                              )}
                    </EmptyStateDescription>
                </EmptyStateHeader>

                {hasViews && (
                    <EmptyStateContent data-testid="offline-copies">
                        {views.map(({ component, url }) => (
                            <Button key={component} variant="outline" asChild>
                                {/* A document, which the service worker answers
                                    whether the browser knows it is offline or
                                    not. */}
                                <a
                                    href={url}
                                    onClick={(event) => {
                                        event.preventDefault();
                                        leavePage(url);
                                    }}
                                >
                                    {viewTitle(component)}
                                </a>
                            </Button>
                        ))}
                    </EmptyStateContent>
                )}
            </EmptyState>
        </main>
    );
}
