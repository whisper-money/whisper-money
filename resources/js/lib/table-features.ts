import {
    type Cell,
    type CellContext,
    type CellData,
    type ColumnDef,
    columnFilteringFeature,
    columnVisibilityFeature,
    createExpandedRowModel,
    createFilteredRowModel,
    createSortedRowModel,
    filterFn_arrIncludes,
    filterFn_equals,
    filterFn_includesString,
    filterFn_inDateRange,
    filterFn_inNumberRange,
    filterFn_weakEquals,
    metaHelper,
    type Row,
    type RowData,
    rowExpandingFeature,
    rowSelectionFeature,
    rowSortingFeature,
    sortFn_alphanumeric,
    sortFn_datetime,
    sortFn_text,
    type Table,
    tableFeatures,
} from '@tanstack/react-table';
import { type CSSProperties } from 'react';

/** What a column definition may tell the components that draw it. */
export interface AppColumnMeta {
    /** Read by the row (e.g. labels under the description), never a cell. */
    isVirtual?: boolean;
    cellClassName?: string;
    cellStyle?: CSSProperties;
    /** The column's name in the column picker when its header isn't text. */
    label?: string;
}

/**
 * The TanStack Table features every table in the app registers. One set for
 * all of them: v9 types a table, row or column by its features, so the shared
 * components (DataTable, SettingsTable, the column picker) can only take
 * tables built from the same set.
 *
 * Each row model passes rows through untouched while its state is empty, so a
 * table that never sorts, filters or expands rows lists them as handed in.
 * The filter and sort functions are the ones `'auto'` picks from.
 */
export const appTableFeatures = tableFeatures({
    columnVisibilityFeature,
    columnFilteringFeature,
    rowSortingFeature,
    rowSelectionFeature,
    rowExpandingFeature,
    filteredRowModel: createFilteredRowModel(),
    sortedRowModel: createSortedRowModel(),
    expandedRowModel: createExpandedRowModel(),
    filterFns: {
        includesString: filterFn_includesString,
        inNumberRange: filterFn_inNumberRange,
        equals: filterFn_equals,
        arrIncludes: filterFn_arrIncludes,
        inDateRange: filterFn_inDateRange,
        weakEquals: filterFn_weakEquals,
    },
    sortFns: {
        alphanumeric: sortFn_alphanumeric,
        datetime: sortFn_datetime,
        text: sortFn_text,
    },
    columnMeta: metaHelper<AppColumnMeta>(),
});

export type AppTableFeatures = typeof appTableFeatures;

/**
 * Spread first into every `useTable` call: the features, plus the v8
 * behaviour v9 changed. v9 collapses every expanded row whenever `data`
 * changes (v8 only did so for grouped rows, which no table here uses), so a
 * forecast group would fold up on each edit of the plan.
 */
export const appTableOptions = {
    features: appTableFeatures,
    autoResetExpanded: false,
} as const;

/** The app's table types, bound to its feature set. */
export type AppTable<TData extends RowData> = Table<AppTableFeatures, TData>;
export type AppRow<TData extends RowData> = Row<AppTableFeatures, TData>;
export type AppCell<
    TData extends RowData,
    TValue extends CellData = CellData,
> = Cell<AppTableFeatures, TData, TValue>;
export type AppCellContext<
    TData extends RowData,
    TValue extends CellData = CellData,
> = CellContext<AppTableFeatures, TData, TValue>;
export type AppColumnDef<
    TData extends RowData,
    TValue extends CellData = CellData,
> = ColumnDef<AppTableFeatures, TData, TValue>;
