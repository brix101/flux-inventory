import { Link, router } from '@inertiajs/react';
import { ArrowDownIcon, ArrowUpDownIcon, ArrowUpIcon } from 'lucide-react';
import type { MouseEvent, ReactNode } from 'react';

import { Checkbox } from '@/components/ui/checkbox';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { cn } from '@/lib/utils';
import type { Column } from '@/types/list';

interface Props<T extends { id: number }> {
    rows: T[];
    columns: Column<T>[];
    /** The record page of a row; the first cell links to it and clicking the row opens it. */
    href: (row: T) => string;
    /** The current `sort` value, such as `name` or `-name`. */
    sort?: string | null;
    onSort?: (column: string) => void;
    /** Ids of the checked rows (current page only). Omit to hide the checkboxes. */
    selected?: number[];
    onSelectedChange?: (ids: number[]) => void;
    /** Names a row for its checkbox ("Select Ana Reyes"). */
    rowLabel?: (row: T) => string;
    /** Shown instead of the table when there are no rows. */
    empty?: ReactNode;
}

const INTERACTIVE = 'a, button, input, select, textarea, label, [role="checkbox"]';

export function DataTable<T extends { id: number }>({
    rows,
    columns,
    href,
    sort,
    onSort,
    selected,
    onSelectedChange,
    rowLabel,
    empty,
}: Props<T>) {
    if (rows.length === 0 && empty) return <>{empty}</>;

    const selectable = selected !== undefined && onSelectedChange !== undefined;
    const allSelected = selectable && rows.length > 0 && rows.every((row) => selected.includes(row.id));
    const someSelected = selectable && !allSelected && rows.some((row) => selected.includes(row.id));

    const toggle = (id: number, checked: boolean) =>
        onSelectedChange?.(checked ? [...(selected ?? []), id] : (selected ?? []).filter((item) => item !== id));

    const open = (event: MouseEvent<HTMLTableRowElement>, row: T) => {
        if ((event.target as HTMLElement).closest(INTERACTIVE)) return;
        if (window.getSelection()?.toString()) return;
        router.visit(href(row));
    };

    return (
        <div className="rounded-lg border">
            <Table>
                <TableHeader>
                    <TableRow>
                        {selectable && (
                            <TableHead className="w-8">
                                <Checkbox
                                    aria-label="Select all on this page"
                                    checked={allSelected}
                                    indeterminate={someSelected}
                                    onCheckedChange={(checked) =>
                                        onSelectedChange(checked ? rows.map((row) => row.id) : [])
                                    }
                                />
                            </TableHead>
                        )}
                        {columns.map((column) => (
                            <TableHead
                                key={column.key}
                                className={column.className}
                                aria-sort={sortState(sort, column.sort)}
                            >
                                {column.sort && onSort ? (
                                    <button
                                        type="button"
                                        className="-mx-1 inline-flex items-center gap-1 rounded px-1 hover:text-foreground"
                                        onClick={() => onSort(column.sort!)}
                                    >
                                        {column.label}
                                        <SortIcon sort={sort} column={column.sort} />
                                    </button>
                                ) : (
                                    column.label
                                )}
                            </TableHead>
                        ))}
                    </TableRow>
                </TableHeader>
                <TableBody>
                    {rows.map((row) => (
                        <TableRow
                            key={row.id}
                            className="cursor-pointer"
                            data-state={selected?.includes(row.id) ? 'selected' : undefined}
                            onClick={(event) => open(event, row)}
                        >
                            {selectable && (
                                <TableCell onClick={(event) => event.stopPropagation()}>
                                    <Checkbox
                                        aria-label={`Select ${rowLabel ? rowLabel(row) : `row ${row.id}`}`}
                                        checked={selected.includes(row.id)}
                                        onCheckedChange={(checked) => toggle(row.id, checked)}
                                    />
                                </TableCell>
                            )}
                            {columns.map((column, index) => (
                                <TableCell key={column.key} className={column.className}>
                                    {index === 0 ? (
                                        <Link href={href(row)} className="block hover:underline">
                                            {column.cell(row)}
                                        </Link>
                                    ) : (
                                        column.cell(row)
                                    )}
                                </TableCell>
                            ))}
                        </TableRow>
                    ))}
                </TableBody>
            </Table>
        </div>
    );
}

function sortState(sort: string | null | undefined, column: string | undefined) {
    if (!column) return undefined;
    if (sort === column) return 'ascending';
    if (sort === `-${column}`) return 'descending';
    return 'none';
}

function SortIcon({ sort, column }: { sort: string | null | undefined; column: string }) {
    const className = cn('size-3.5', sort !== column && sort !== `-${column}` && 'opacity-40');
    if (sort === column) return <ArrowUpIcon className={className} />;
    if (sort === `-${column}`) return <ArrowDownIcon className={className} />;
    return <ArrowUpDownIcon className={className} />;
}
