import { type SharedData } from '@/types';
import { type Page } from '@inertiajs/core';
import { toast } from 'sonner';

/**
 * Toast the `success` / `error` flash a visit came back with. Called from
 * each action's `onSuccess`, so the same message twice in a row ("Draft
 * saved.") still shows twice, and a visit that lands on another page (save
 * a new draft, delete one) still shows its message.
 */
export function toastFlash(page: Page): void {
    const { flash } = page.props as unknown as SharedData;

    if (flash?.error) {
        toast.error(flash.error);
    }

    if (flash?.success) {
        toast.success(flash.success);
    }
}
