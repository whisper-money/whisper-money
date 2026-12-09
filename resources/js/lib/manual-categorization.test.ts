import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
    manualCategorizationCount,
    onManualCategorization,
    recordManualCategorization,
} from './manual-categorization';

describe('manual categorization count', () => {
    beforeEach(() => {
        window.sessionStorage.clear();
    });

    it('adds up over the session and tells listeners the new total', () => {
        const listener = vi.fn();
        const stop = onManualCategorization(listener);

        recordManualCategorization();
        recordManualCategorization(3);

        expect(manualCategorizationCount('user-1')).toBe(4);
        expect(listener).toHaveBeenLastCalledWith(4);

        stop();
        recordManualCategorization();
        expect(listener).toHaveBeenCalledTimes(2);
    });

    it('drops a count another account left in this tab', () => {
        expect(manualCategorizationCount('user-1')).toBe(0);
        recordManualCategorization(4);

        expect(manualCategorizationCount('user-2')).toBe(0);
        recordManualCategorization();
        expect(manualCategorizationCount('user-2')).toBe(1);
    });

    it('ignores nothing categorized and a garbled stored value', () => {
        window.sessionStorage.setItem('manual-categorizations', 'garbled');
        expect(manualCategorizationCount('user-1')).toBe(0);

        recordManualCategorization(0);
        expect(window.sessionStorage.getItem('manual-categorizations')).toBe(
            'garbled',
        );
    });
});
