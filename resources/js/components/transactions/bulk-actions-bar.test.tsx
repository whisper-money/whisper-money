import { type MobileSelectionMode } from '@/hooks/use-mobile-selection-mode';
import { type Category } from '@/types/category';
import { type Label } from '@/types/label';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { type ComponentProps } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BulkActionsBar } from './bulk-actions-bar';

vi.mock('@/hooks/use-locale', () => ({
    useLocale: () => 'en-US',
}));

const categories = [
    {
        id: 'category-1',
        name: 'Groceries',
        icon: 'ShoppingCart',
        color: 'green',
    },
] as unknown as Category[];

const labels: Label[] = [
    {
        id: 'label-1',
        user_id: 'user-1',
        name: 'Work',
        color: 'blue',
        created_at: '2026-05-11T00:00:00.000000Z',
        updated_at: '2026-05-11T00:00:00.000000Z',
        deleted_at: null,
    },
];

function renderBar(props: Partial<ComponentProps<typeof BulkActionsBar>> = {}) {
    const handlers = {
        onCategoryChange: vi.fn(),
        onLabelsChange: vi.fn(),
        onShareChange: vi.fn(),
        onNotesChange: vi.fn(),
        onDelete: vi.fn(),
        onReEvaluateRules: vi.fn(),
        onSelectAll: vi.fn(),
        onClear: vi.fn(),
    };

    render(
        <BulkActionsBar
            selectedCount={3}
            categories={categories}
            labels={labels}
            {...handlers}
            {...props}
        />,
    );

    return handlers;
}

function press(key: string) {
    fireEvent.keyDown(document.activeElement ?? document.body, { key });
}

describe('BulkActionsBar', () => {
    it('renders nothing without a selection', () => {
        renderBar({ selectedCount: 0 });

        expect(screen.queryByRole('toolbar')).not.toBeInTheDocument();
    });

    it('shows the count and offers to select every matching row', () => {
        const { onSelectAll } = renderBar();

        expect(screen.getByTestId('bulk-selected-count')).toHaveTextContent(
            '3',
        );

        fireEvent.click(screen.getByTestId('bulk-select-all'));

        expect(onSelectAll).toHaveBeenCalledOnce();
    });

    it('opens the category picker on C and applies the pick', async () => {
        const { onCategoryChange } = renderBar();

        press('c');
        fireEvent.click(await screen.findByText('Groceries'));

        expect(onCategoryChange).toHaveBeenCalledWith('category-1');
    });

    it('opens the label picker on L', async () => {
        const { onLabelsChange } = renderBar();

        press('l');
        fireEvent.click(await screen.findByText('Work'));

        expect(onLabelsChange).toHaveBeenCalledWith(['label-1']);
    });

    it('re-evaluates the rules on R', () => {
        const { onReEvaluateRules } = renderBar();

        press('r');

        expect(onReEvaluateRules).toHaveBeenCalledOnce();
    });

    it('asks to delete on Backspace and on Delete', () => {
        const { onDelete } = renderBar();

        press('Backspace');
        press('Delete');

        expect(onDelete).toHaveBeenCalledTimes(2);
    });

    it('clears the selection on Escape', () => {
        const { onClear } = renderBar();

        press('Escape');

        expect(onClear).toHaveBeenCalledOnce();
    });

    it('leaves Escape to an open picker, which closes without clearing', async () => {
        const { onClear } = renderBar();

        press('c');
        await screen.findByText('Groceries');
        press('Escape');

        expect(screen.queryByText('Groceries')).not.toBeInTheDocument();
        expect(onClear).not.toHaveBeenCalled();
    });

    it('offers no delete while every matching row is selected', () => {
        const { onDelete } = renderBar({ isSelectingAll: true });

        press('Backspace');

        expect(onDelete).not.toHaveBeenCalled();
        expect(
            screen.queryByRole('button', { name: /Delete/ }),
        ).not.toBeInTheDocument();
        expect(screen.getByText('All matching filters')).toBeInTheDocument();
    });

    it('ignores the shortcuts while an update is running', () => {
        const { onReEvaluateRules, onDelete, onClear } = renderBar({
            isUpdating: true,
        });

        press('r');
        press('Backspace');
        press('c');
        press('Escape');

        expect(onReEvaluateRules).not.toHaveBeenCalled();
        expect(onDelete).not.toHaveBeenCalled();
        expect(screen.queryByText('Groceries')).not.toBeInTheDocument();
        expect(onClear).not.toHaveBeenCalled();
    });
});

describe('BulkActionsBar on a narrow desktop column', () => {
    afterEach(() => {
        vi.restoreAllMocks();
    });

    /** A content column narrower than the bar laid out in full. */
    function crowd() {
        vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(
            600,
        );
        vi.spyOn(HTMLElement.prototype, 'scrollWidth', 'get').mockReturnValue(
            900,
        );
    }

    it('keeps every control, shrinking the actions to icons', () => {
        crowd();
        renderBar();

        expect(screen.getByRole('toolbar')).toHaveAttribute('data-compact');
        expect(screen.getByTestId('bulk-selected-count')).toHaveTextContent(
            '3',
        );

        for (const name of [
            'Select all matching filters',
            'Category',
            'Labels',
            'Apply rules',
            'Delete',
            'Clear selection',
        ]) {
            expect(screen.getByRole('button', { name })).toBeInTheDocument();
        }

        expect(
            screen.getByTestId('bulk-category-trigger'),
        ).not.toHaveTextContent('Category');
    });

    it('names the action and its key in a tooltip', async () => {
        crowd();
        renderBar();

        fireEvent.focus(screen.getByRole('button', { name: 'Apply rules' }));

        const tooltip = await screen.findByRole('tooltip');

        expect(tooltip).toHaveTextContent('Apply rules');
        expect(tooltip.querySelector('kbd')).toHaveTextContent('R');
    });

    it('still answers the shortcuts', () => {
        crowd();
        const { onReEvaluateRules } = renderBar();

        press('r');

        expect(onReEvaluateRules).toHaveBeenCalledOnce();
    });

    it('lays the actions out in full when the column has room', () => {
        renderBar();

        expect(screen.getByRole('toolbar')).not.toHaveAttribute('data-compact');
        expect(screen.getByTestId('bulk-category-trigger')).toHaveTextContent(
            'Category',
        );
    });
});

function mobileSelection(
    overrides: Partial<MobileSelectionMode> = {},
): MobileSelectionMode {
    const forRows = {
        isMobile: true,
        isActive: true,
        enterWith: vi.fn(),
        toggleRow: vi.fn(),
    };

    return {
        ...forRows,
        forRows,
        selectedCount: 3,
        allVisibleSelected: false,
        clear: vi.fn(),
        toggleAllVisible: vi.fn(),
        ...overrides,
    };
}

function openMoreActions() {
    fireEvent.pointerDown(
        screen.getByRole('button', { name: 'More actions' }),
        {
            button: 0,
            ctrlKey: false,
        },
    );
}

describe('BulkActionsBar on the phone', () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('renders the compact bar, with no shortcuts, while selecting', () => {
        const { onReEvaluateRules, onClear } = renderBar({
            selectionMode: mobileSelection(),
        });

        expect(screen.getByTestId('bulk-selected-count')).toHaveTextContent(
            '3 transactions',
        );
        expect(
            screen.getByRole('button', { name: 'Labels' }),
        ).toBeInTheDocument();

        press('r');
        press('Escape');

        expect(onReEvaluateRules).not.toHaveBeenCalled();
        expect(onClear).not.toHaveBeenCalled();
    });

    it('counts a single ticked row in the singular', () => {
        renderBar({
            selectedCount: 1,
            selectionMode: mobileSelection({ selectedCount: 1 }),
        });

        expect(screen.getByTestId('bulk-selected-count')).toHaveTextContent(
            '1 transaction',
        );
    });

    it('renders nothing while no row is ticked', () => {
        renderBar({ selectionMode: mobileSelection({ isActive: false }) });

        expect(screen.queryByRole('toolbar')).not.toBeInTheDocument();
    });

    it('opens the category picker as a drawer and applies the pick', async () => {
        // vaul reads it when the drawer opens; jsdom ships none.
        vi.stubGlobal('matchMedia', () => ({ matches: false }));
        const { onCategoryChange } = renderBar({
            selectionMode: mobileSelection(),
        });

        fireEvent.click(screen.getByTestId('bulk-category-trigger'));

        const drawer = await screen.findByRole('dialog', {
            name: 'Change category',
        });
        expect(drawer).toHaveAccessibleDescription('3 transactions selected');

        fireEvent.click(await screen.findByText('Groceries'));

        expect(onCategoryChange).toHaveBeenCalledWith('category-1');
    });

    it('focuses the category search inside the tap, so a phone shows its keyboard', async () => {
        vi.stubGlobal('matchMedia', () => ({ matches: false }));
        renderBar({ selectionMode: mobileSelection() });
        const trigger = screen.getByTestId('bulk-category-trigger');
        let focusedDuringTap: Element | null = null;
        const readFocus = () => (focusedDuringTap = document.activeElement);
        // On document, so it runs after React's handlers for the same click.
        document.addEventListener('click', readFocus);

        fireEvent.click(trigger);
        document.removeEventListener('click', readFocus);

        // iOS only raises the keyboard for a focus() made in the tap itself.
        expect(focusedDuringTap).toBeInstanceOf(HTMLInputElement);
        const search = await screen.findByPlaceholderText(
            'Search categories...',
        );
        await waitFor(() => expect(search).toHaveFocus());
        expect(
            document.querySelectorAll('[data-keyboard-stand-in]'),
        ).toHaveLength(0);
    });

    it('offers the rest behind the ⋯ menu', async () => {
        const selectionMode = mobileSelection();
        const { onReEvaluateRules, onDelete, onSelectAll } = renderBar({
            selectionMode,
        });

        openMoreActions();
        fireEvent.click(await screen.findByText('Apply rules'));
        openMoreActions();
        fireEvent.click(await screen.findByText('Delete 3'));
        openMoreActions();
        fireEvent.click(await screen.findByText('Select all matching filters'));
        openMoreActions();
        fireEvent.click(await screen.findByText('Clear selection'));

        expect(onReEvaluateRules).toHaveBeenCalledOnce();
        expect(onDelete).toHaveBeenCalledOnce();
        expect(onSelectAll).toHaveBeenCalledOnce();
        expect(selectionMode.toggleAllVisible).toHaveBeenCalledOnce();
        expect(selectionMode.clear).toHaveBeenCalledOnce();
    });

    it('disables delete while every matching row is selected', async () => {
        const onSelectOnlyVisible = vi.fn();
        const selectionMode = mobileSelection();
        renderBar({
            isSelectingAll: true,
            onSelectOnlyVisible,
            selectionMode,
        });

        expect(screen.getByTestId('bulk-selected-count')).toHaveTextContent(
            'All matching filters',
        );

        openMoreActions();

        expect(
            (await screen.findByText('Delete')).closest('[role="menuitem"]'),
        ).toHaveAttribute('data-disabled');

        fireEvent.click(screen.getByText('Only visible'));
        openMoreActions();
        fireEvent.click(await screen.findByText('Deselect all'));

        expect(onSelectOnlyVisible).toHaveBeenCalledOnce();
        // Drops "all matching filters" too, not just the loaded rows.
        expect(selectionMode.clear).toHaveBeenCalledOnce();
        expect(selectionMode.toggleAllVisible).not.toHaveBeenCalled();
    });
});

describe('BulkActionsBar: my share', () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('opens the share presets on S and applies one', async () => {
        const onShareChange = vi.fn();
        renderBar({ onShareChange });

        press('s');
        const menu = await screen.findByTestId('bulk-share-menu');
        expect(menu).toHaveTextContent('My share of 3 transactions');
        fireEvent.click(screen.getByRole('button', { name: /^50\s?%$/ }));

        expect(onShareChange).toHaveBeenCalledWith(50);
    });

    it("hands every row back to its account's share", async () => {
        const onShareChange = vi.fn();
        renderBar({ onShareChange });

        fireEvent.click(screen.getByTestId('bulk-share-trigger'));
        fireEvent.click(
            await screen.findByRole('button', { name: "Use each account's" }),
        );

        expect(onShareChange).toHaveBeenCalledWith(null);
    });

    it('takes any other percentage behind "Other"', async () => {
        const onShareChange = vi.fn();
        renderBar({ onShareChange });

        fireEvent.click(screen.getByTestId('bulk-share-trigger'));
        fireEvent.click(
            await screen.findByRole('button', { name: 'Other share' }),
        );
        fireEvent.change(screen.getByLabelText('Percentage'), {
            target: { value: '40,5' },
        });
        fireEvent.click(screen.getByRole('button', { name: 'Apply' }));

        expect(onShareChange).toHaveBeenCalledWith(40.5);
    });

    it('opens as a drawer from the phone bar', async () => {
        vi.stubGlobal('matchMedia', () => ({ matches: false }));
        const onShareChange = vi.fn();
        renderBar({ onShareChange, selectionMode: mobileSelection() });

        fireEvent.click(screen.getByRole('button', { name: 'My share' }));

        const drawer = await screen.findByRole('dialog', { name: 'My share' });
        expect(drawer).toHaveAccessibleDescription('3 transactions selected');
        fireEvent.click(screen.getByRole('button', { name: /^33\s?%$/ }));

        expect(onShareChange).toHaveBeenCalledWith(33);
    });
});

describe('BulkActionsBar: note', () => {
    afterEach(() => {
        vi.unstubAllGlobals();
    });

    it('opens the note on N and applies it to every selected row', async () => {
        const onNotesChange = vi.fn();
        renderBar({ onNotesChange });

        press('n');
        const form = await screen.findByTestId('bulk-note-form');
        expect(form).toHaveTextContent('Note for 3 transactions');
        fireEvent.change(screen.getByLabelText('Note'), {
            target: { value: '  Shared dinner  ' },
        });
        fireEvent.click(screen.getByRole('button', { name: 'Apply' }));

        expect(onNotesChange).toHaveBeenCalledWith('Shared dinner');
        await waitFor(() =>
            expect(screen.queryByTestId('bulk-note-form')).toBeNull(),
        );
    });

    it('applies the note on ⌘⏎, since Enter writes a new line', async () => {
        const onNotesChange = vi.fn();
        renderBar({ onNotesChange });

        fireEvent.click(screen.getByTestId('bulk-note-trigger'));
        const field = await screen.findByLabelText('Note');
        fireEvent.change(field, { target: { value: 'Trip' } });
        fireEvent.keyDown(field, { key: 'Enter', ctrlKey: true });

        expect(onNotesChange).toHaveBeenCalledWith('Trip');
    });

    it('removes the notes when it is applied empty', async () => {
        const onNotesChange = vi.fn();
        renderBar({ onNotesChange, isSelectingAll: true });

        fireEvent.click(screen.getByTestId('bulk-note-trigger'));
        expect(await screen.findByTestId('bulk-note-form')).toHaveTextContent(
            'Note for every matching transaction',
        );
        fireEvent.click(
            screen.getByRole('button', {
                name: 'Remove the notes of every matching transaction',
            }),
        );

        expect(onNotesChange).toHaveBeenCalledWith(null);
    });

    it('never removes the notes on ⌘⏎, only on a click', async () => {
        const onNotesChange = vi.fn();
        renderBar({ onNotesChange });

        fireEvent.click(screen.getByTestId('bulk-note-trigger'));
        const field = await screen.findByLabelText('Note');
        fireEvent.keyDown(field, { key: 'Enter', ctrlKey: true });

        expect(onNotesChange).not.toHaveBeenCalled();
        expect(
            screen.getByRole('button', {
                name: 'Remove the notes of 3 transactions',
            }),
        ).toBeInTheDocument();
    });

    it('opens as a drawer from the phone bar’s ⋯ menu', async () => {
        vi.stubGlobal('matchMedia', () => ({ matches: false }));
        const onNotesChange = vi.fn();
        renderBar({ onNotesChange, selectionMode: mobileSelection() });

        openMoreActions();
        fireEvent.click(await screen.findByText('Note'));

        const drawer = await screen.findByRole('dialog', { name: 'Note' });
        expect(drawer).toHaveAccessibleDescription('3 transactions selected');
        fireEvent.change(screen.getByRole('textbox', { name: 'Note' }), {
            target: { value: 'Trip' },
        });
        fireEvent.click(screen.getByRole('button', { name: 'Apply' }));

        expect(onNotesChange).toHaveBeenCalledWith('Trip');
    });
});
