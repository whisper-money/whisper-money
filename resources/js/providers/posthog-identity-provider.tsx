import { identifyUser, resetPostHog } from '@/lib/posthog';
import type { User } from '@/types/index.d';
import type { Page } from '@inertiajs/core';
import { router } from '@inertiajs/react';
import { useEffect, useState, type ReactNode } from 'react';

interface PostHogIdentityProviderProps {
    children: ReactNode;
    initialUser: User | null;
}

/** Keeps PostHog's identity on the signed-in user across Inertia navigations. */
export function PostHogIdentityProvider({
    children,
    initialUser,
}: PostHogIdentityProviderProps) {
    const [currentUser, setCurrentUser] = useState<User | null>(initialUser);

    useEffect(() => {
        const unsubscribe = router.on('navigate', (event) => {
            const page = event.detail.page as Page<{
                auth?: { user?: User };
            }>;

            setCurrentUser(page.props?.auth?.user ?? null);
        });

        return () => {
            unsubscribe();
        };
    }, []);

    useEffect(() => {
        if (!currentUser) {
            resetPostHog();
            return;
        }

        identifyUser(currentUser.id, {
            email: currentUser.email,
            name: currentUser.name,
        });
    }, [currentUser]);

    return children;
}
