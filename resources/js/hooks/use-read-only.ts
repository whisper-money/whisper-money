import { useOfflineStatus } from './use-offline-status';

/**
 * True while the app cannot reach the server: what is on screen can be read,
 * not changed. Disable a screen's main write actions with it; anything missed
 * is still stopped by `installOfflineWriteGuard()`.
 */
export function useReadOnly(): boolean {
    return !useOfflineStatus().isOnline;
}

/**
 * For a form that sends back everything it was filled with: it must not open on
 * a copy either, or saving would undo what changed elsewhere since.
 */
export function useEditLocked(): boolean {
    const { isOnline, cachedAt } = useOfflineStatus();

    return !isOnline || cachedAt !== null;
}
