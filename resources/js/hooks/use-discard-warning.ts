import { useRef, useState } from 'react';

export interface Leave {
    /** Whether leaving loses anything; without it, `proceed` runs at once. */
    hasChanges: boolean;
    proceed: () => void;
    /** Set when only a view inside the dialog closes, and the dialog stays. */
    staysInDialog?: boolean;
}

/**
 * Asks before a dialog, or a view inside it, closes over changes that were not
 * saved. Send every way out but a successful save through `leave`, the
 * browser's back included: the warning has no history entry of its own, so
 * back on it reaches the `leave` of whatever is under it, which closes it. Its
 * own entry would sit under that one's, which only gets its entry back once
 * the warning is already open (`useBackCloses`).
 *
 * Put `contentRef` on the dialog's content and spread `warning` on a
 * `DiscardChangesDialog`.
 */
export function useDiscardWarning({ isSaving }: { isSaving: boolean }) {
    const contentRef = useRef<HTMLDivElement>(null);
    const focusAfterWarning = useRef<HTMLElement | null>(null);
    // The way out being asked about; null while the warning is closed.
    const [pending, setPending] = useState<Leave | null>(null);

    function leave(way: Leave) {
        // A save on its way can't be discarded any more, and if it fails the
        // form has to be here to try again.
        if (isSaving) {
            return;
        }

        // The browser's back, on the warning.
        if (pending) {
            setPending(null);

            return;
        }

        if (!way.hasChanges) {
            way.proceed();

            return;
        }

        const focused = document.activeElement;
        focusAfterWarning.current =
            focused instanceof HTMLElement &&
            contentRef.current?.contains(focused)
                ? focused
                : contentRef.current;
        setPending(way);
    }

    return {
        contentRef,
        leave,
        warning: {
            open: pending !== null,
            onKeepEditing: () => setPending(null),
            onDiscard: () => {
                focusAfterWarning.current = pending?.staysInDialog
                    ? contentRef.current
                    : null;
                setPending(null);
                pending?.proceed();
            },
            onRestoreFocus: () => focusAfterWarning.current?.focus(),
        },
    };
}
