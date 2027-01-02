import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { DataTablePagination } from './data-table-pagination';

describe('DataTablePagination', () => {
    it('shows the count of the rows on screen', () => {
        render(
            <DataTablePagination
                displayedCount={4}
                rowCountLabel="4 of 10 rows"
            />,
        );

        expect(screen.getByText('4 of 10 rows')).toBeTruthy();
    });

    it('prints nothing for an empty list rather than a stray zero', () => {
        const { container } = render(
            <DataTablePagination displayedCount={0} rowCountLabel="0 rows" />,
        );

        expect(container.textContent).toBe('');
    });
});
