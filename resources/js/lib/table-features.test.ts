import {
    type ColumnVisibilityState,
    type ExpandedState,
    type SortingState,
    useTable,
} from '@tanstack/react-table';
import { act, renderHook } from '@testing-library/react';
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { type AppColumnDef, appTableOptions } from './table-features';

interface Item {
    id: string;
    name: string;
    amount: number;
    children?: Item[];
}

const items: Item[] = [
    { id: '1', name: 'Groceries', amount: 30 },
    { id: '2', name: 'rent', amount: 900 },
    {
        id: '3',
        name: 'Bills',
        amount: 120,
        children: [{ id: '3a', name: 'Water', amount: 20 }],
    },
];

const columns: AppColumnDef<Item>[] = [
    { accessorKey: 'name' },
    { accessorKey: 'amount' },
];

function useItemsTable(data: Item[] = items) {
    const [sorting, setSorting] = useState<SortingState>([]);
    const [columnVisibility, setColumnVisibility] =
        useState<ColumnVisibilityState>({});
    const [expanded, setExpanded] = useState<ExpandedState>({});

    const table = useTable({
        ...appTableOptions,
        data,
        columns,
        getRowId: (item) => item.id,
        getSubRows: (item) => item.children,
        state: { sorting, columnVisibility, expanded },
        onExpandedChange: setExpanded,
        onSortingChange: setSorting,
        onColumnVisibilityChange: setColumnVisibility,
    });

    // Read while rendering, as every table here does.
    const rows = table.getRowModel().rows;

    return { table, rows, columnVisibility, expanded };
}

const ids = (rows: { id: string }[]) => rows.map((row) => row.id);

describe('appTableFeatures', () => {
    it('lists the rows as handed in while nothing sorts, filters or expands them', () => {
        const { result } = renderHook(() => useItemsTable());

        expect(ids(result.current.table.getRowModel().rows)).toEqual([
            '1',
            '2',
            '3',
        ]);
    });

    it("filters a text column with 'auto', ignoring case, as v8 did", () => {
        const { result } = renderHook(() => useItemsTable());

        act(() => result.current.table.getColumn('name')?.setFilterValue('RE'));

        expect(ids(result.current.table.getRowModel().rows)).toEqual(['2']);
    });

    it("filters a number column with 'auto' by range", () => {
        const { result } = renderHook(() => useItemsTable());

        act(() =>
            result.current.table
                .getColumn('amount')
                ?.setFilterValue([100, 1000]),
        );

        expect(ids(result.current.table.getRowModel().rows)).toEqual([
            '2',
            '3',
        ]);
    });

    it("sorts a text column with 'auto'", () => {
        const { result } = renderHook(() => useItemsTable());

        act(() => result.current.table.getColumn('name')?.toggleSorting(false));

        expect(ids(result.current.table.getRowModel().rows)).toEqual([
            '3',
            '1',
            '2',
        ]);
    });

    it('expands a row into its sub-rows', () => {
        const { result } = renderHook(() => useItemsTable());

        act(() => result.current.table.getRow('3').toggleExpanded(true));

        expect(ids(result.current.table.getRowModel().rows)).toEqual([
            '1',
            '2',
            '3',
            '3a',
        ]);
    });

    it('keeps expanded rows expanded when the data changes, as v8 did', async () => {
        const { result, rerender } = renderHook(
            ({ data }) => useItemsTable(data),
            { initialProps: { data: items } },
        );

        act(() => result.current.table.getRow('3').toggleExpanded(true));
        await act(async () => rerender({ data: [...items] }));

        expect(result.current.expanded).toEqual({ '3': true });
        expect(ids(result.current.rows)).toContain('3a');
    });

    it('keeps column visibility keyed by column id, the shape stored for users', () => {
        const { result } = renderHook(() => useItemsTable());

        act(() =>
            result.current.table.getColumn('amount')?.toggleVisibility(false),
        );

        expect(result.current.columnVisibility).toEqual({ amount: false });
        expect(
            result.current.table.getVisibleLeafColumns().map((c) => c.id),
        ).toEqual(['name']);
    });
});
