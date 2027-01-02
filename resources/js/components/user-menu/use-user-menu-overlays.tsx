import { IntegrationRequestsDrawer } from '@/components/integration-requests/lazy-integration-requests-drawer';
import { SupportDialog } from '@/components/support-dialog';
import { type SharedData, type User } from '@/types';
import { usePage } from '@inertiajs/react';
import { type ReactNode, useState } from 'react';

/**
 * What every place that opens the user menu needs besides the menu: the
 * reader, and the dialogs two of its entries open (support, integration
 * requests), rendered outside the menu so they outlive it.
 */
export function useUserMenuOverlays(): {
    handlers: {
        user: User;
        onOpenSupport: () => void;
        onOpenIntegrationRequests: () => void;
    };
    overlays: ReactNode;
} {
    const { auth } = usePage<SharedData>().props;
    const [supportOpen, setSupportOpen] = useState(false);
    const [integrationRequestsOpen, setIntegrationRequestsOpen] =
        useState(false);

    return {
        handlers: {
            user: auth.user,
            onOpenSupport: () => setSupportOpen(true),
            onOpenIntegrationRequests: () => setIntegrationRequestsOpen(true),
        },
        overlays: (
            <>
                <SupportDialog
                    open={supportOpen}
                    onOpenChange={setSupportOpen}
                    user={auth.user}
                />
                <IntegrationRequestsDrawer
                    open={integrationRequestsOpen}
                    onOpenChange={setIntegrationRequestsOpen}
                />
            </>
        ),
    };
}
