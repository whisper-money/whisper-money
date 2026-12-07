import { __ } from '@/utils/i18n';
import { router } from '@inertiajs/react';
import { useEffect } from 'react';

/**
 * Ask before leaving the editor with unsaved changes: the browser's own
 * prompt for a reload or a closed tab, a confirm for a link inside the app.
 * Saving and deleting are not page visits away (they are not GETs), and
 * partial reloads (the send dialog's audience count) stay on the page.
 */
export function useUnsavedChangesGuard(active: boolean): void {
    useEffect(() => {
        if (!active) {
            return;
        }

        const warnBeforeUnload = (event: BeforeUnloadEvent) => {
            event.preventDefault();
            // Still what Chromium and Safari read to show their prompt.
            event.returnValue = '';
        };

        window.addEventListener('beforeunload', warnBeforeUnload);

        const stopListening = router.on('before', (event) => {
            const { visit } = event.detail;

            if (visit.method !== 'get' || visit.only.length > 0) {
                return;
            }

            if (!window.confirm(__('Leave without saving your changes?'))) {
                event.preventDefault();
            }
        });

        return () => {
            window.removeEventListener('beforeunload', warnBeforeUnload);
            stopListening();
        };
    }, [active]);
}
