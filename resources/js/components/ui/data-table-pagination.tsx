interface DataTablePaginationProps {
    rowCountLabel: string;
    displayedCount: number;
    children?: React.ReactNode;
}

export function DataTablePagination({
    displayedCount,
    rowCountLabel,
    children,
}: DataTablePaginationProps) {
    return (
        <div className="flex flex-wrap items-center justify-end gap-2">
            {!!displayedCount && (
                <div className="text-muted-foreground flex-1 text-sm">
                    {rowCountLabel}
                </div>
            )}
            {children}
        </div>
    );
}

