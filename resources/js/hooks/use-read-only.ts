import { useOfflineStatus } from './use-offline-status';

/**
 * True while the app cannot reach the server: what is on screen can be read,
 * not changed. Disable a screen's main write actions with it; anything missed
 * is still stopped by `installOfflineWriteGuard()`.
 */
export function useReadOnly(): boolean {
    return !useOfflineStatus().isOnline;
}
