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

        expect(manualCategorizationCount()).toBe(4);
        expect(listener).toHaveBeenLastCalledWith(4);

        stop();
        recordManualCategorization();
        expect(listener).toHaveBeenCalledTimes(2);
    });

    it('ignores nothing categorized and a garbled stored value', () => {
        window.sessionStorage.setItem('manual-categorizations', 'garbled');
        expect(manualCategorizationCount()).toBe(0);

        recordManualCategorization(0);
        expect(window.sessionStorage.getItem('manual-categorizations')).toBe(
            'garbled',
        );
    });
});
