/** A click on a toast (its Undo) is not one outside the overlay: it stays open. */
export function keepOpenOnToast(event: Event) {
    if (
        event.target instanceof Element &&
        event.target.closest('[data-sonner-toast]')
    ) {
        event.preventDefault();
    }
}
