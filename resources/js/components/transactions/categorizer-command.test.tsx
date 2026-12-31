import {
    expectFoodListedWithSubcategories,
    expectHighlighted,
    listedOptions,
    searchableCategories,
} from '@/lib/category-tree.fixture';
import { type ServerTransaction } from '@/types/transaction';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { createRef } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { CategorizerCommand } from './categorizer-command';

describe('CategorizerCommand search', () => {
    it('lists the subcategories of a matching parent and assigns the parent on Enter', async () => {
        const onCategorySelect = vi.fn();
        render(
            <CategorizerCommand
                sortedCategories={searchableCategories}
                animationState="idle"
                currentTransaction={{ id: 'tx-1' } as ServerTransaction}
                searchValue="food"
                onSearchChange={vi.fn()}
                onCategorySelect={onCategorySelect}
                commandInputRef={createRef<HTMLInputElement>()}
            />,
        );

        await expectFoodListedWithSubcategories();
        fireEvent.keyDown(screen.getByPlaceholderText('Search categories...'), {
            key: 'Enter',
        });

        expect(onCategorySelect).toHaveBeenCalledWith(
            expect.objectContaining({ id: 'food' }),
        );
    });
});

function renderCommand(onCategorySelect = vi.fn(), searchValue = '') {
    return render(
        <CategorizerCommand
            sortedCategories={searchableCategories}
            animationState="idle"
            currentTransaction={{ id: 'tx-1' } as ServerTransaction}
            searchValue={searchValue}
            onSearchChange={vi.fn()}
            onCategorySelect={onCategorySelect}
            commandInputRef={createRef<HTMLInputElement>()}
        />,
    );
}

const searchInput = () => screen.getByPlaceholderText('Search categories...');

describe('CategorizerCommand first match', () => {
    it('assigns the matching subcategory on Enter, not its parent', async () => {
        const onCategorySelect = vi.fn();
        renderCommand(onCategorySelect, 'groc');

        expect(listedOptions()).toEqual(['Food', 'Groceries']);
        await expectHighlighted('Groceries');
        fireEvent.keyDown(searchInput(), { key: 'Enter' });

        expect(onCategorySelect).toHaveBeenCalledWith(
            expect.objectContaining({ id: 'groceries' }),
        );
    });

    it('moves with the arrows from the match', async () => {
        renderCommand(vi.fn(), 'groc');
        await expectHighlighted('Groceries');

        fireEvent.keyDown(searchInput(), { key: 'ArrowUp' });
        await expectHighlighted('Food');
    });
});

describe('CategorizerCommand list', () => {
    it('heads each parent with its subcategories and gathers the rest last', () => {
        renderCommand();

        expect(screen.getByText('Other categories')).toBeTruthy();
        expect(listedOptions()).toEqual([
            'Food',
            'Groceries',
            'Restaurants',
            'Transport',
        ]);
    });

    // Enter used to file the transaction under whatever sorted first.
    it('highlights nothing until the user moves, so Enter files nothing', async () => {
        const onCategorySelect = vi.fn();
        renderCommand(onCategorySelect);
        await act(async () => {});

        expect(screen.queryByRole('option', { selected: true })).toBeNull();
        fireEvent.keyDown(searchInput(), { key: 'Enter' });
        expect(onCategorySelect).not.toHaveBeenCalled();

        fireEvent.keyDown(searchInput(), { key: 'ArrowDown' });
        await act(async () => {});
        expect(
            screen.getByRole('option', { selected: true }),
        ).toHaveTextContent('Food');

        fireEvent.keyDown(searchInput(), { key: 'Enter' });
        expect(onCategorySelect).toHaveBeenCalledWith(
            expect.objectContaining({ id: 'food' }),
        );
    });

    it('starts over with nothing highlighted for the next transaction', async () => {
        const { rerender } = renderCommand();
        fireEvent.keyDown(searchInput(), { key: 'ArrowDown' });
        await act(async () => {});
        expect(screen.getByRole('option', { selected: true })).toBeTruthy();

        rerender(
            <CategorizerCommand
                sortedCategories={searchableCategories}
                animationState="idle"
                currentTransaction={{ id: 'tx-2' } as ServerTransaction}
                searchValue=""
                onSearchChange={vi.fn()}
                onCategorySelect={vi.fn()}
                commandInputRef={createRef<HTMLInputElement>()}
            />,
        );
        await act(async () => {});

        expect(screen.queryByRole('option', { selected: true })).toBeNull();
    });
});
