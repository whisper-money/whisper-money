import { describe, expect, it } from 'vitest';
import { shareHtmlBudget } from './render-mode';

describe('shareHtmlBudget', () => {
    it('gives each markup an equal part when all of them are long', () => {
        expect(shareHtmlBudget([9000, 8000], 7500)).toEqual([3750, 3750]);
    });

    it('hands what a short markup leaves to the longer ones', () => {
        expect(shareHtmlBudget([6000, 1500], 7500)).toEqual([6000, 1500]);
        expect(shareHtmlBudget([9000, 1000, 500], 7500)).toEqual([
            6000, 1000, 500,
        ]);
    });

    it('has nothing to share without dialogs', () => {
        expect(shareHtmlBudget([], 7500)).toEqual([]);
    });
});
