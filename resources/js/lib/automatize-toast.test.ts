import { toast } from 'sonner';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
    dismissAutomatizeToast,
    showAutomatizeToast,
} from './automatize-toast';

vi.mock('@/lib/posthog', () => ({ captureEvent: vi.fn() }));
vi.mock('sonner', () => ({ toast: { success: vi.fn(), dismiss: vi.fn() } }));

const show = () =>
    showAutomatizeToast({
        source: 'transaction_table',
        onAutomatize: () => {},
    });

describe('showAutomatizeToast', () => {
    beforeEach(() => {
        let id = 0;
        vi.mocked(toast.success).mockImplementation(() => ++id);
    });

    afterEach(() => {
        dismissAutomatizeToast();
        vi.clearAllMocks();
    });

    it('takes down the last one, and only that one, before showing another', () => {
        show();
        // Sonner reads a dismissal without an id as "all of them".
        expect(toast.dismiss).not.toHaveBeenCalled();

        show();
        expect(vi.mocked(toast.dismiss).mock.calls).toEqual([[1]]);
    });

    it('dismisses the one that is up, once', () => {
        show();
        dismissAutomatizeToast();
        dismissAutomatizeToast();

        expect(vi.mocked(toast.dismiss).mock.calls).toEqual([[1]]);
    });
});
