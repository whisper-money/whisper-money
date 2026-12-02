import { EmptyState, EmptyStateDescription } from '@/components/ui/empty-state';
import {
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
} from '@/components/ui/table';
import {
    type AppColumnMeta,
    type AppRow,
    type AppTable,
} from '@/lib/table-features';
import { flexRender, type RowData } from '@tanstack/react-table';
import { type ReactNode } from 'react';

/** Exported so pages rendering their own rows can style cells the same way. */
export function cellClassName(
    meta: AppColumnMeta | undefined,
): string | undefined {
    return meta?.cellClassName;
}

/** The row a table gets when it has no per-row context menu of its own. */
function PlainRow<TData extends RowData>({ row }: { row: AppRow<TData> }) {
    return (
        <TableRow>
            {row.getVisibleCells().map((cell) => (
                <TableCell
                    key={cell.id}
                    className={cellClassName(cell.column.columnDef.meta)}
                >
                    {flexRender(cell.column.columnDef.cell, cell.getContext())}
                </TableCell>
            ))}
        </TableRow>
    );
}

/**
 * The bordered table the settings pages list their records in. Deliberately not
 * the virtualized DataTable: these lists are short, and each page renders its
 * own row component (they carry a per-row context menu).
 *
 * Tables rendered here must set `getRowId` to the record id. Row keys fall back
 * to the row index otherwise, and because these lists reorder on rename, React
 * would hand a mounted row (and the edit dialog inside it) a different record.
 */
export function SettingsTable<TData extends RowData>({
    table,
    emptyMessage,
    renderRow = (row) => <PlainRow key={row.id} row={row} />,
}: {
    table: AppTable<TData>;
    emptyMessage: string;
    renderRow?: (row: AppRow<TData>) => ReactNode;
}) {
    const rows = table.getRowModel().rows;

    return (
        // Scrolls rather than clips: the accounts table is wider than a phone.
        <div className="overflow-x-auto rounded-md border">
            <Table>
                <TableHeader>
                    {table.getHeaderGroups().map((headerGroup) => (
                        <TableRow key={headerGroup.id}>
                            {headerGroup.headers.map((header) => (
                                <TableHead
                                    key={header.id}
                                    className={cellClassName(
                                        header.column.columnDef.meta,
                                    )}
                                >
                                    {header.isPlaceholder
                                        ? null
                                        : flexRender(
                                              header.column.columnDef.header,
                                              header.getContext(),
                                          )}
                                </TableHead>
                            ))}
                        </TableRow>
                    ))}
                </TableHeader>
                <TableBody>
                    {rows.length ? (
                        rows.map(renderRow)
                    ) : (
                        <TableRow>
                            <TableCell
                                colSpan={table.getAllColumns().length}
                                className="p-0 whitespace-normal"
                            >
                                <EmptyState size="inline">
                                    <EmptyStateDescription>
                                        {emptyMessage}
                                    </EmptyStateDescription>
                                </EmptyState>
                            </TableCell>
                        </TableRow>
                    )}
                </TableBody>
            </Table>
        </div>
    );
}
