import { Link, router } from '@inertiajs/react';
import { ArrowDownIcon, ArrowUpDownIcon, ArrowUpIcon, ChevronDownIcon, ChevronRightIcon } from 'lucide-react';
import { useState } from 'react';
import type { MouseEvent, ReactNode } from 'react';

import { Checkbox } from '@/components/ui/checkbox';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { formatCount, withGroupHeaders } from '@/lib/list-query';
import { cn } from '@/lib/utils';
import type { Column, GroupHeader } from '@/types/list';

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
    /** The Group by headers on this page, from the server (empty when the list isn't grouped). */
    groups?: GroupHeader[];
    /** The row's group key (its `groupKey`), matching a header's `key`; undefined for no group. */
    groupOf?: (row: T) => string | undefined;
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
    groups,
    groupOf,
}: Props<T>) {
    const grouped = groupOf !== undefined && groups !== undefined && groups.length > 0;
    // Collapsed groups belong to this page of this grouping: a new page, sort or group by (whose
    // rows or headers differ) starts expanded again, though Inertia's preserveState keeps this
    // component alive.
    const view = `${grouped ? groups.map((group) => group.key).join('|') : ''}:${rows.map((row) => row.id).join(',')}`;
    const [collapsed, setCollapsed] = useState<{ view: string; keys: string[] }>({ view, keys: [] });
    const collapsedKeys = collapsed.view === view ? collapsed.keys : [];

    if (rows.length === 0 && empty) return <>{empty}</>;

    const selectable = selected !== undefined && onSelectedChange !== undefined;
    const allSelected = selectable && rows.length > 0 && rows.every((row) => selected.includes(row.id));
    const someSelected = selectable && !allSelected && rows.some((row) => selected.includes(row.id));

    const toggle = (id: number, checked: boolean) =>
        onSelectedChange?.(checked ? [...(selected ?? []), id] : (selected ?? []).filter((item) => item !== id));

    const toggleGroup = (key: string) =>
        setCollapsed({
            view,
            keys: collapsedKeys.includes(key) ? collapsedKeys.filter((item) => item !== key) : [...collapsedKeys, key],
        });
    const columnCount = columns.length + (selectable ? 1 : 0);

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
                    {withGroupHeaders(rows, grouped ? groupOf : undefined).map((item) => {
                        if (item.type === 'header') {
                            const header = groups?.find((group) => group.key === item.key);
                            const isCollapsed = collapsedKeys.includes(item.key);
                            return (
                                <TableRow key={`group-${item.id}`} className="bg-muted/50 hover:bg-muted/50">
                                    <TableCell colSpan={columnCount} className="py-1.5">
                                        <button
                                            type="button"
                                            className="inline-flex items-center gap-1.5 rounded px-1 font-medium hover:text-foreground"
                                            aria-expanded={!isCollapsed}
                                            onClick={() => toggleGroup(item.key)}
                                        >
                                            {isCollapsed ? (
                                                <ChevronRightIcon className="size-4" />
                                            ) : (
                                                <ChevronDownIcon className="size-4" />
                                            )}
                                            {header?.label ?? item.key}
                                            {header && (
                                                <span className="font-normal text-muted-foreground">
                                                    ({formatCount(header.count)})
                                                </span>
                                            )}
                                        </button>
                                    </TableCell>
                                </TableRow>
                            );
                        }

                        const row = item.row;
                        const rowGroup = grouped ? groupOf(row) : undefined;
                        if (rowGroup !== undefined && collapsedKeys.includes(rowGroup)) return null;
                        return (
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
                        );
                    })}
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
