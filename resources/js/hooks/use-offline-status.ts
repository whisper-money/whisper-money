import {
    getOfflineStatus,
    getServerOfflineStatus,
    subscribeToOfflineStatus,
    type OfflineStatus,
} from '@/lib/offline/offline-status';
import { useSyncExternalStore } from 'react';

/**
 * Whether the app can reach the server, and how old the data on screen is.
 *
 * - `isOnline`: false while the browser is offline or the last request died on
 *   the network.
 * - `cachedAt`: when the page on screen was cached (epoch ms), from the offline
 *   page cache or the service worker; null once fresh data from the server has
 *   replaced it.
 */
export function useOfflineStatus(): OfflineStatus {
    return useSyncExternalStore(
        subscribeToOfflineStatus,
        getOfflineStatus,
        getServerOfflineStatus,
    );
}
