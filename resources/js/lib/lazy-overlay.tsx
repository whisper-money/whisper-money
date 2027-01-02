import { reloadOnChunkLoadError } from '@/lib/chunk-load-recovery';
import { getStorage } from '@/lib/safe-storage';
import { __ } from '@/utils/i18n';
import { type ComponentType, useEffect, useEffectEvent, useState } from 'react';
import { toast } from 'sonner';

interface OverlayProps {
    open: boolean;
    onOpenChange: (open: boolean) => void;
}

/**
 * A dialog, drawer or sheet whose code loads the first time it opens, for the
 * heavy ones the app's frame can open from any page: most visits never do, and
 * all of it used to be read before the page could draw.
 *
 * It stays mounted once opened, so closing still animates and what was typed
 * is there on the way back. The service worker downloads these parts ahead of
 * time along with the main views, so they open offline too.
 *
 * Not `React.lazy`: Suspense holds back what replaces a fallback for 300 ms,
 * and a part that cannot load would take the whole page with it, for good.
 */
export function lazyOverlay<Props extends OverlayProps>(
    load: () => Promise<ComponentType<Props>>,
): ComponentType<Props> {
    return function LazyOverlay(props: Props) {
        const [Overlay, setOverlay] = useState<ComponentType<Props> | null>(
            null,
        );
        const isNeeded = props.open && !Overlay;

        const giveUp = useEffectEvent((error: unknown) => {
            // A deploy may have removed the file: the new page has its own.
            // Without a connection there may be no page to go to.
            if (
                navigator.onLine &&
                reloadOnChunkLoadError(error, {
                    storage: getStorage('session'),
                })
            ) {
                return;
            }
            toast.error(
                __('We could not reach the server. Check your connection.'),
            );
            props.onOpenChange(false);
        });

        useEffect(() => {
            if (!isNeeded) {
                return;
            }
            let isCurrent = true;
            load().then(
                (loaded) => isCurrent && setOverlay(() => loaded),
                (error: unknown) => isCurrent && giveUp(error),
            );

            return () => {
                isCurrent = false;
            };
        }, [isNeeded]);

        return Overlay && <Overlay {...props} />;
    };
}
