import { router } from '@inertiajs/react';
import {
    CircleCheckIcon,
    InfoIcon,
    Loader2Icon,
    OctagonXIcon,
    TriangleAlertIcon,
} from 'lucide-react';
import { useEffect, useState } from 'react';
import { Toaster } from 'sonner';

/** The region of the uncategorized notice: `toasterId` of its toast. */
export const NOTICE_TOASTER_ID = 'notice';

/** Clears the mobile tab bar. */
const MOBILE_BOTTOM = '110px';

const isOnboardingPath = () =>
    typeof window !== 'undefined' &&
    window.location.pathname.startsWith('/onboarding');

/**
 * Onboarding toasts open at the top; everywhere else they are lifted off the
 * bottom to clear the mobile tab bar.
 *
 * The wizard has no tab bar, but every step pins its own action to the bottom
 * of the screen, and a toast down there lands on top of it: at 390px the
 * network toast covered "Let's go" outright and ate the tap — on the very
 * screen where a dropped request makes the user want to press it again. The
 * top is the only edge of a step that holds nothing but a progress bar, and it
 * stays right however tall a footer grows.
 *
 * The uncategorized notice stays up until it is answered, so it has a region of
 * its own at the edge. The other toasts stack among themselves above it, by the
 * room it says it takes (`--notice-room`).
 */
export function AppToaster() {
    const [isOnboarding, setIsOnboarding] = useState(isOnboardingPath);

    useEffect(() => {
        return router.on('navigate', () => setIsOnboarding(isOnboardingPath()));
    }, []);

    return (
        <>
            <Toaster
                id={NOTICE_TOASTER_ID}
                className="notice-toaster"
                mobileOffset={{ bottom: MOBILE_BOTTOM }}
                // Alt+T is for the other toasts: two lists asking for the focus
                // hand it back to the page.
                hotkey={[]}
            />
            <Toaster
                richColors
                position={isOnboarding ? 'top-center' : undefined}
                offset={{ bottom: 'calc(24px + var(--notice-room))' }}
                mobileOffset={
                    isOnboarding
                        ? undefined
                        : {
                              bottom: `calc(${MOBILE_BOTTOM} + var(--notice-room))`,
                          }
                }
                icons={{
                    success: <CircleCheckIcon className="size-4" />,
                    info: <InfoIcon className="size-4" />,
                    warning: <TriangleAlertIcon className="size-4" />,
                    error: <OctagonXIcon className="size-4" />,
                    loading: <Loader2Icon className="size-4 animate-spin" />,
                }}
            />
        </>
    );
}
