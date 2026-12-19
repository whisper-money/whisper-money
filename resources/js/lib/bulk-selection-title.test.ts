import { describe, expect, it } from 'vitest';
import { bulkSelectionTitle } from './bulk-selection-title';

const TITLES = {
    all: () => 'every row',
    one: () => 'one row',
    many: (count: number) => `${count} rows`,
};

describe('bulkSelectionTitle', () => {
    it('names one row, several rows or every matching row', () => {
        expect(bulkSelectionTitle(1, false, TITLES)).toBe('one row');
        expect(bulkSelectionTitle(3, false, TITLES)).toBe('3 rows');
        expect(bulkSelectionTitle(1, true, TITLES)).toBe('every row');
    });
});
