import {
    searchableCategories as categories,
    expectFoodListedWithSubcategories,
    listedOptions,
} from '@/lib/category-tree.fixture';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { CategoryCombobox } from './category-combobox';

function search(query: string) {
    const onValueChange = vi.fn();
    render(
        <CategoryCombobox
            value={null}
            onValueChange={onValueChange}
            categories={categories}
        />,
    );

    fireEvent.click(screen.getByRole('combobox'));
    const input = screen.getByPlaceholderText('Search categories...');
    fireEvent.change(input, { target: { value: query } });

    return { input, onValueChange };
}

describe('CategoryCombobox search', () => {
    it('lists the subcategories of a matching parent and picks the parent on Enter', async () => {
        const { input, onValueChange } = search('food');

        await expectFoodListedWithSubcategories();
        fireEvent.keyDown(input, { key: 'Enter' });

        expect(onValueChange).toHaveBeenCalledWith('food');
    });

    it('shows a matching subcategory under its parent without its siblings', () => {
        search('groc');

        expect(listedOptions()).toEqual(['Food', 'Groceries']);
    });
});

function openDrawer(value: string | null = null) {
    // vaul reads it when the drawer opens; jsdom ships none.
    vi.stubGlobal('matchMedia', () => ({ matches: false }));
    const onValueChange = vi.fn();
    render(
        <CategoryCombobox
            value={value}
            onValueChange={onValueChange}
            categories={categories}
            drawer={{
                title: 'Change category',
                description: '1 transaction selected',
            }}
        />,
    );
    fireEvent.click(screen.getByRole('combobox'));

    return { onValueChange };
}

function typeSearch(query: string) {
    fireEvent.change(screen.getByPlaceholderText('Search categories...'), {
        target: { value: query },
    });
}

describe('CategoryCombobox as a drawer', () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('lists Uncategorized apart, then the tree with subcategories indented under their parent', async () => {
        openDrawer();

        await screen.findByRole('dialog', { name: 'Change category' });
        expect(listedOptions()).toEqual([
            'Uncategorized',
            'Food',
            'Groceries',
            'Restaurants',
            'Transport',
        ]);
        expect(screen.getByRole('separator')).toBeInTheDocument();
        expect(screen.getByRole('option', { name: 'Food' })).toHaveStyle({
            paddingLeft: '12px',
        });
        expect(screen.getByRole('option', { name: 'Groceries' })).toHaveStyle({
            paddingLeft: '50px',
        });
    });

    it('marks the current category, not the row cmdk highlights first', async () => {
        openDrawer('groceries');

        await screen.findByRole('dialog', { name: 'Change category' });
        const checked = screen
            .getAllByRole('option')
            .filter((option) => option.dataset.checked === 'true');
        expect(checked.map((option) => option.textContent)).toEqual([
            'GroceriesSelected',
        ]);
    });

    it("flattens the list while searching and names a subcategory's parent under it", async () => {
        openDrawer();
        await screen.findByRole('dialog', { name: 'Change category' });

        typeSearch('groc');

        expect(listedOptions()).toEqual(['GroceriesFood']);
        expect(screen.queryByRole('separator')).not.toBeInTheDocument();
        expect(screen.getByRole('option')).toHaveStyle({
            paddingLeft: '12px',
        });
    });

    it('lists a matching parent with its subcategories, flat', async () => {
        openDrawer();
        await screen.findByRole('dialog', { name: 'Change category' });

        typeSearch('food');

        expect(listedOptions()).toEqual([
            'Food',
            'GroceriesFood',
            'RestaurantsFood',
        ]);
    });

    it('says so when nothing matches, and the clear button brings the list back', async () => {
        openDrawer();
        await screen.findByRole('dialog', { name: 'Change category' });

        typeSearch('zzz');

        expect(screen.getByText('No results')).toBeInTheDocument();
        expect(
            screen.getByText('No category matches “zzz”'),
        ).toBeInTheDocument();

        const list = document.querySelector<HTMLElement>('[cmdk-list]')!;
        list.scrollTop = 120;
        fireEvent.click(screen.getByRole('button', { name: 'Clear search' }));

        expect(list.scrollTop).toBe(0);

        expect(screen.getByPlaceholderText('Search categories...')).toHaveValue(
            '',
        );
        expect(listedOptions()).toHaveLength(5);
        expect(
            screen.queryByRole('button', { name: 'Clear search' }),
        ).not.toBeInTheDocument();
    });

    it('picks a subcategory with a tap and closes', async () => {
        const { onValueChange } = openDrawer();
        const drawer = await screen.findByRole('dialog', {
            name: 'Change category',
        });

        fireEvent.click(screen.getByRole('option', { name: 'Restaurants' }));

        expect(onValueChange).toHaveBeenCalledWith('restaurants');
        await waitFor(() =>
            expect(drawer).toHaveAttribute('data-state', 'closed'),
        );
    });
});

describe('CategoryCombobox as a popover', () => {
    it('keeps its rows and offers no clear button', () => {
        search('food');

        expect(listedOptions()).toEqual(['Food', 'Groceries', 'Restaurants']);
        expect(
            screen.queryByRole('button', { name: 'Clear search' }),
        ).not.toBeInTheDocument();
    });
});
