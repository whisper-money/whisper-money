import { lazyOverlay } from '@/lib/lazy-overlay';

/** The user menu's sheet, loaded the first time it opens: it brings an animation library. */
export const UserMenuSheet = lazyOverlay(() =>
    import('./user-menu-sheet').then((module) => module.UserMenuSheet),
);
