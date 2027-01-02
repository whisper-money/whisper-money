import { setBrowserOnline } from '@/lib/offline/offline-status';
import {
    act,
    cleanup,
    fireEvent,
    render,
    screen,
} from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import BudgetsIndex, { budgetTypeFilterFromUrl } from './index';

interface DialogMockProps {
    trigger?: React.ReactNode;
    onOpenChange?: (open: boolean) => void;
}

const replace = vi.fn();
const patch = vi.fn();
let pageUrl = '/budgets';

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    router: {
        replace: (...args: unknown[]) => replace(...args),
        patch: (...args: unknown[]) => patch(...args),
    },
    usePage: () => ({ url: pageUrl, props: {} }),
}));

vi.mock('@/actions/App/Http/Controllers/BudgetController', () => ({
    index: () => ({ url: '/budgets' }),
    reorder: { url: () => '/planning/reorder' },
}));

// Driving a real dnd-kit drag in jsdom tests the sortable list, not the page.
// What matters here is what the page does with the ids the dialog hands back,
// so the dialog is reduced to a button that replays its list backwards.
vi.mock('@/components/shared/planning-reorder-dialog', () => ({
    PlanningReorderDialog: ({
        items,
        onReorder,
    }: {
        items: { id: string }[];
        onReorder: (ids: string[]) => void;
    }) => (
        <button
            onClick={() =>
                onReorder([...items.map((item) => item.id)].reverse())
            }
        >
            reverse-order
        </button>
    ),
}));

vi.mock('@/layouts/app/app-sidebar-layout', () => ({
    default: ({ children }: { children: React.ReactNode }) => (
        <div>{children}</div>
    ),
}));

// The name is rendered in its own node so the archived tests can tell the
// cards apart while the rest keep matching on the plain marker.
vi.mock('@/components/budgets/budget-list-card', () => ({
    BudgetListCard: ({ budget }: { budget: { name?: string } }) => (
        <div>
            <span>budget-card</span>
            <span>{budget.name}</span>
        </div>
    ),
}));

vi.mock('@/components/savings-goals/savings-goal-list-card', () => ({
    SavingsGoalListCard: ({
        savingsGoal,
    }: {
        savingsGoal: { name?: string };
    }) => (
        <div>
            <span>goal-card</span>
            <span>{savingsGoal.name}</span>
        </div>
    ),
}));

// The page mounts each dialog up to three times: once as the header button,
// once as the list's trailing card, and once controlled at the bottom. Only the
// uncontrolled ones render a trigger, so the mocks mirror that.
vi.mock('@/components/budgets/create-budget-dialog', () => ({
    CreateBudgetDialog: ({ trigger, onOpenChange }: DialogMockProps) =>
        onOpenChange ? null : (
            <div>{trigger ? 'create-budget-header' : 'create-budget'}</div>
        ),
}));

vi.mock('@/components/savings-goals/create-savings-goal-dialog', () => ({
    CreateSavingsGoalDialog: ({ onOpenChange }: DialogMockProps) =>
        onOpenChange ? null : <div>create-goal</div>,
}));

vi.mock('@/components/savings-goals/monthly/monthly-savings-section', () => ({
    MonthlySavingsSection: ({ goals }: { goals: { name: string }[] }) => (
        <div>
            monthly-section: {goals.map((monthly) => monthly.name).join(', ')}
        </div>
    ),
}));

vi.mock('@/components/savings-goals/monthly/monthly-savings-goal-card', () => ({
    MonthlySavingsGoalCard: ({
        savingsGoal,
    }: {
        savingsGoal: { name?: string };
    }) => <div>monthly-card: {savingsGoal.name}</div>,
}));

vi.mock('@/components/shared/create-placeholder-card', () => ({
    CreatePlaceholderCard: ({ children }: { children: React.ReactNode }) => (
        <div>create-either: {children}</div>
    ),
}));

const budget = { id: '1', name: 'Groceries' } as never;
const goal = { id: '2', name: 'Japan trip' } as never;

function renderPage() {
    return render(
        <BudgetsIndex
            budgets={[budget]}
            savingsGoals={[goal]}
            currencyCode="EUR"
        />,
    );
}

beforeEach(() => {
    replace.mockClear();
    patch.mockClear();
    pageUrl = '/budgets';
});

describe('budgetTypeFilterFromUrl', () => {
    it('parses the show query param', () => {
        expect(budgetTypeFilterFromUrl('/budgets')).toBe('all');
        expect(budgetTypeFilterFromUrl('/budgets?show=budgets')).toBe(
            'budgets',
        );
        expect(budgetTypeFilterFromUrl('/budgets?show=goals')).toBe('goals');
        expect(budgetTypeFilterFromUrl('/budgets?show=nonsense')).toBe('all');
    });
});

describe('BudgetsIndex filter', () => {
    it('shows both types in one list by default', () => {
        renderPage();

        expect(screen.getByText('budget-card')).toBeInTheDocument();
        expect(screen.getByText('goal-card')).toBeInTheDocument();
    });

    it('does not split the list into per-type sections', () => {
        renderPage();

        // The page itself is titled Budgets: only its <h1> carries the name.
        expect(screen.getAllByRole('heading', { name: 'Budgets' })).toEqual([
            screen.getByRole('heading', { level: 1 }),
        ]);
        expect(
            screen.queryByRole('heading', { name: 'Savings Goals' }),
        ).not.toBeInTheDocument();
    });

    it('shows only savings goals and updates the URL when filtering', () => {
        renderPage();

        fireEvent.click(screen.getByRole('radio', { name: 'Savings Goals' }));

        expect(screen.queryByText('budget-card')).not.toBeInTheDocument();
        expect(screen.getByText('goal-card')).toBeInTheDocument();
        expect(replace).toHaveBeenCalledWith({
            url: '/budgets?show=goals',
            preserveScroll: true,
            preserveState: true,
        });
    });

    it('restores the filter from the URL on load', () => {
        pageUrl = '/budgets?show=budgets';
        renderPage();

        expect(screen.getByText('budget-card')).toBeInTheDocument();
        expect(screen.queryByText('goal-card')).not.toBeInTheDocument();
    });

    it('falls back to all when the active filter is deselected', () => {
        renderPage();

        const budgetsItem = screen.getByRole('radio', { name: 'Budgets' });
        fireEvent.click(budgetsItem);
        fireEvent.click(budgetsItem);

        expect(screen.getByText('budget-card')).toBeInTheDocument();
        expect(screen.getByText('goal-card')).toBeInTheDocument();
        expect(replace).toHaveBeenLastCalledWith({
            url: '/budgets',
            preserveScroll: true,
            preserveState: true,
        });
    });
});

describe('BudgetsIndex offline', () => {
    it('disables creating and reordering', () => {
        renderPage();
        act(() => setBrowserOnline(false));

        expect(screen.getByRole('button', { name: 'Create' })).toBeDisabled();
        expect(
            screen.getByRole('button', { name: 'Edit order' }),
        ).toBeDisabled();

        act(() => setBrowserOnline(true));
        expect(screen.getByRole('button', { name: 'Create' })).toBeEnabled();
    });
});

describe('BudgetsIndex create card', () => {
    it('offers both types when the list is unfiltered', () => {
        renderPage();

        expect(screen.getByText(/create-either/)).toBeInTheDocument();
    });

    it('creates the type being filtered on instead of asking again', () => {
        renderPage();

        fireEvent.click(screen.getByRole('radio', { name: 'Budgets' }));
        expect(screen.getByText('create-budget')).toBeInTheDocument();
        expect(screen.queryByText(/create-either/)).not.toBeInTheDocument();

        fireEvent.click(screen.getByRole('radio', { name: 'Savings Goals' }));
        expect(screen.getByText('create-goal')).toBeInTheDocument();
    });
});

const archivedBudget = {
    id: '3',
    name: 'Old budget',
    archived_at: '2026-03-01T00:00:00Z',
} as never;
const archivedGoal = {
    id: '4',
    name: 'Old goal',
    archived_at: '2026-03-01T00:00:00Z',
} as never;

function renderWithArchived(
    props: Partial<Parameters<typeof BudgetsIndex>[0]> = {},
) {
    render(
        <BudgetsIndex
            budgets={[budget, archivedBudget]}
            savingsGoals={[goal, archivedGoal]}
            currencyCode="EUR"
            {...props}
        />,
    );
}

describe('BudgetsIndex archived section', () => {
    it('keeps archived budgets and goals out of the live list', () => {
        renderWithArchived();

        expect(screen.getByText('Groceries')).toBeInTheDocument();
        expect(screen.getByText('Japan trip')).toBeInTheDocument();
        expect(screen.queryByText('Old budget')).not.toBeInTheDocument();
        expect(screen.queryByText('Old goal')).not.toBeInTheDocument();
    });

    it('counts both types together and reveals them on click', () => {
        renderWithArchived();

        fireEvent.click(screen.getByText('Archived (2)'));

        expect(screen.getByText('Old budget')).toBeInTheDocument();
        expect(screen.getByText('Old goal')).toBeInTheDocument();
    });

    it('still shows archived budgets when there are no savings goals', () => {
        renderWithArchived({ savingsGoals: [] });

        fireEvent.click(screen.getByText('Archived (1)'));

        expect(screen.getByText('Old budget')).toBeInTheDocument();
    });

    it('narrows the archived section with the type filter', () => {
        renderWithArchived();

        fireEvent.click(screen.getByRole('radio', { name: 'Budgets' }));
        fireEvent.click(screen.getByText('Archived (1)'));

        expect(screen.getByText('Old budget')).toBeInTheDocument();
        expect(screen.queryByText('Old goal')).not.toBeInTheDocument();
    });

    it('hides the section entirely when nothing is archived', () => {
        renderWithArchived({ budgets: [budget], savingsGoals: [goal] });

        expect(screen.queryByText(/^Archived/)).not.toBeInTheDocument();
    });

    // The create card asks "is the list empty", and an archived-only list is
    // empty as far as the live grid is concerned.
    it('still offers the create card when everything is archived', () => {
        renderWithArchived({ budgets: [archivedBudget], savingsGoals: [] });

        expect(screen.getByText(/create-either/)).toBeInTheDocument();
    });
});

const secondBudget = { id: '5', name: 'Rent' } as never;

function reorderPayload() {
    return (patch.mock.calls[0][1] as { items: unknown[] }).items;
}

describe('BudgetsIndex reordering', () => {
    it('persists both types in one ordered list', () => {
        renderPage();

        fireEvent.click(screen.getByText('reverse-order'));

        expect(patch.mock.calls[0][0]).toBe('/planning/reorder');
        expect(reorderPayload()).toEqual([
            { id: '2', type: 'goal' },
            { id: '1', type: 'budget' },
        ]);
        expect(patch.mock.calls[0][2]).toEqual({
            preserveScroll: true,
            preserveState: true,
            only: ['budgets', 'savingsGoals'],
        });
    });

    it('persists the whole live list when the type filter hides some of it', () => {
        render(
            <BudgetsIndex
                budgets={[budget, secondBudget]}
                savingsGoals={[goal]}
                currencyCode="EUR"
            />,
        );

        fireEvent.click(screen.getByRole('radio', { name: 'Budgets' }));
        fireEvent.click(screen.getByText('reverse-order'));

        // The goal was filtered out of the drag but keeps the slot it had, so
        // only the two budgets swap around it.
        expect(reorderPayload()).toEqual([
            { id: '5', type: 'budget' },
            { id: '2', type: 'goal' },
            { id: '1', type: 'budget' },
        ]);
    });

    it('leaves archived items out of the order it persists', () => {
        renderWithArchived();

        fireEvent.click(screen.getByText('reverse-order'));

        expect(reorderPayload()).toEqual([
            { id: '2', type: 'goal' },
            { id: '1', type: 'budget' },
        ]);
    });

    it('offers the reorder dialog only when there is something to reorder', () => {
        renderPage();
        expect(screen.getByLabelText('Edit order')).toBeInTheDocument();

        cleanup();
        render(<BudgetsIndex budgets={[budget]} currencyCode="EUR" />);
        expect(screen.queryByLabelText('Edit order')).not.toBeInTheDocument();
    });
});

describe('BudgetsIndex monthly savings', () => {
    const emergency = {
        id: '3',
        name: 'Emergency fund',
        kind: 'monthly',
        archived_at: null,
    } as never;
    const oldFund = {
        id: '4',
        name: 'Old fund',
        kind: 'monthly',
        archived_at: '2026-09-01T00:00:00Z',
    } as never;

    function renderWithMonthly() {
        return render(
            <BudgetsIndex
                budgets={[budget]}
                savingsGoals={[goal]}
                monthlySavingsGoals={[emergency, oldFund]}
                currencyCode="EUR"
            />,
        );
    }

    it('shows running monthly goals in their own section, outside the list', () => {
        renderWithMonthly();

        expect(
            screen.getByText('monthly-section: Emergency fund'),
        ).toBeTruthy();
        expect(screen.queryByText('monthly-card: Emergency fund')).toBeNull();

        cleanup();
    });

    it('hides the section when only budgets are shown', () => {
        pageUrl = '/budgets?show=budgets';
        renderWithMonthly();

        expect(screen.queryByText(/monthly-section/)).toBeNull();

        cleanup();
    });

    it('puts an archived monthly goal in the archived section', () => {
        renderWithMonthly();

        fireEvent.click(screen.getByText(/Archived \(1\)/));

        expect(screen.getByText('monthly-card: Old fund')).toBeTruthy();

        cleanup();
    });
});
