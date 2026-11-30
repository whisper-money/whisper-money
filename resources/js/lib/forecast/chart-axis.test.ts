import { describe, expect, it } from 'vitest';
import { roundTicks } from './chart-axis';

describe('roundTicks', () => {
    it('gives three or four round values covering the range', () => {
        const ticks = roundTicks(980000, 1230000);

        expect(ticks.length).toBeGreaterThanOrEqual(3);
        expect(ticks.length).toBeLessThanOrEqual(4);
        expect(ticks[0]).toBeLessThanOrEqual(980000);
        expect(ticks[ticks.length - 1]).toBeGreaterThanOrEqual(1230000);
        expect(ticks).toEqual([800000, 1000000, 1200000, 1400000]);
    });

    it('takes in negative balances and zero', () => {
        const ticks = roundTicks(-50000, 300000);

        expect(ticks[0]).toBeLessThanOrEqual(-50000);
        expect(ticks[ticks.length - 1]).toBeGreaterThanOrEqual(300000);
        expect(ticks.length).toBeLessThanOrEqual(4);
        expect(ticks).toContain(0);
    });

    it('does not collapse a flat range', () => {
        expect(roundTicks(500000, 500000).length).toBeGreaterThanOrEqual(3);
    });
});
