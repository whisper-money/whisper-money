/** What Radix and vaul render for an open dialog, sheet, drawer or popover. */
const OPEN_OVERLAY =
    '[role="dialog"][data-state="open"], [role="alertdialog"][data-state="open"]';

/**
 * Whether remounting the page now would take something from under the user: an
 * open overlay, with whatever its form holds, or a text field being typed in.
 */
export function isUserEditing(): boolean {
    const focused = document.activeElement;
    const isTyping =
        (focused instanceof HTMLInputElement ||
            focused instanceof HTMLTextAreaElement) &&
        focused.value !== '';

    return isTyping || document.querySelector(OPEN_OVERLAY) !== null;
}

/**
 * Calls back whenever {@link isUserEditing} may have changed. Watches the DOM
 * rather than each primitive, so every overlay counts without registering.
 */
export function watchUserEditing(callback: () => void): () => void {
    const observer = new MutationObserver(callback);
    // Later: during `focusout` the next field has no focus yet.
    const onField = () => window.setTimeout(callback);

    observer.observe(document.body, {
        subtree: true,
        childList: true,
        attributeFilter: ['data-state'],
    });
    document.addEventListener('focusout', onField);
    document.addEventListener('input', onField);

    return () => {
        observer.disconnect();
        document.removeEventListener('focusout', onField);
        document.removeEventListener('input', onField);
    };
}
