import {
    expectHighlighted,
    listedOptions,
    searchableCategories,
} from '@/lib/category-tree.fixture';
import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { CategoryFacetList } from './transaction-filters-facets';

it('ticks the matching subcategory on Enter, not its parent', async () => {
    const onChange = vi.fn();
    render(
        <CategoryFacetList
            categories={searchableCategories}
            selectedIds={[]}
            onChange={onChange}
        />,
    );
    const input = screen.getByPlaceholderText('Search categories...');
    fireEvent.change(input, { target: { value: 'groc' } });

    expect(listedOptions()).toEqual(['Food', 'Groceries']);
    await expectHighlighted('Groceries');
    fireEvent.keyDown(input, { key: 'Enter' });

    expect(onChange).toHaveBeenCalledWith(['groceries']);
});
