import { Link, router, usePage } from '@inertiajs/react';
import { ArrowDownIcon, ArrowUpDownIcon, ArrowUpIcon, ChevronDownIcon, ChevronRightIcon } from 'lucide-react';
import { useState } from 'react';
import type { MouseEvent, ReactNode } from 'react';

import { ColumnChooser } from '@/components/list/column-chooser';
import { useTableScroll } from '@/components/list/use-table-scroll';
import { Checkbox } from '@/components/ui/checkbox';
import { TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import {
    browserStorage,
    hasOfferedChanges,
    hideableColumns,
    linkColumnKey,
    listColumnsKey,
    readColumnChanges,
    shownColumns,
    storeColumnChanges,
    withColumnChange,
    withoutOfferedChanges,
    type ColumnChanges,
} from '@/lib/list-columns';
import { formatCount, withGroupHeaders } from '@/lib/list-query';
import { cn } from '@/lib/utils';
import type { SharedProps } from '@/types';
import type { Column, GroupHeader } from '@/types/list';

interface Props<T extends { id: number }> {
    /** Names the list in each user's stored column choice (`products`, `stock-moves`): keep it stable. */
    name: string;
    rows: T[];
    /** Every column the user may see; the column chooser decides which are shown. */
    columns: Column<T>[];
    /** The record page of a row; the link column (the first, or the one marked `link`) links to it and clicking the row opens it. */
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

// Header cells stay at the top of the table's own scroll area. Sticky cells leave collapsed table borders
// behind, so their lines are inset shadows.
const HEAD = 'sticky top-0 z-20 bg-background text-muted-foreground shadow-[inset_0_-1px_0_var(--color-border)]';
// Edge shadows are darker in dark mode, as strong as the right-edge gradient there.
const HEAD_EDGE =
    'shadow-[inset_0_-1px_0_var(--color-border),inset_-1px_0_0_var(--color-border),6px_0_8px_-6px_rgb(0_0_0/0.2)] dark:shadow-[inset_0_-1px_0_var(--color-border),inset_-1px_0_0_var(--color-border),6px_0_8px_-6px_rgb(0_0_0/0.6)]';
// A pinned body cell is solid (columns slide under it) yet matches its row's hover, open-menu and selected tint.
// (Written out in full: Tailwind only finds whole class names.)
const PINNED_BODY =
    'z-10 bg-background transition-colors group-hover/row:bg-[color-mix(in_srgb,var(--color-muted)_50%,var(--color-background))] group-has-aria-expanded/row:bg-[color-mix(in_srgb,var(--color-muted)_50%,var(--color-background))] group-data-[state=selected]/row:bg-muted';
const BODY_EDGE =
    'shadow-[inset_-1px_0_0_var(--color-border),6px_0_8px_-6px_rgb(0_0_0/0.2)] dark:shadow-[inset_-1px_0_0_var(--color-border),6px_0_8px_-6px_rgb(0_0_0/0.6)]';
const CHOOSER_EDGE = 'shadow-[inset_1px_0_0_var(--color-border),inset_0_-1px_0_var(--color-border)]';
const CHOOSER_SHADOW =
    'shadow-[inset_1px_0_0_var(--color-border),inset_0_-1px_0_var(--color-border),-6px_0_8px_-6px_rgb(0_0_0/0.2)] dark:shadow-[inset_1px_0_0_var(--color-border),inset_0_-1px_0_var(--color-border),-6px_0_8px_-6px_rgb(0_0_0/0.6)]';
const SHADOW = 'pointer-events-none absolute top-0 w-6 from-black/10 to-transparent dark:from-black/40';

export function DataTable<T extends { id: number }>({
    name,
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
    const [changes, chooseColumns] = useColumnChanges(name);
    const [scrollRef, scroll] = useTableScroll();

    // In a box where the table would be, right under the toolbar, rather than alone mid-page.
    if (rows.length === 0 && empty) return <div className="rounded-lg border py-8">{empty}</div>;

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
    const hideable = hideableColumns(columns);
    const shown = shownColumns(columns, changes);
    const linkKey = linkColumnKey(columns);
    const chooser = hideable.length > 0;
    const columnCount = shown.length + (selectable ? 1 : 0) + (chooser ? 1 : 0);

    const open = (event: MouseEvent<HTMLTableRowElement>, row: T) => {
        if ((event.target as HTMLElement).closest(INTERACTIVE)) return;
        if (window.getSelection()?.toString()) return;
        router.visit(href(row));
    };

    // The last pinned column on the left carries the edge and the shadow once columns slide under it.
    const leftEdge = scroll.stuck ? 'link' : scroll.left && selectable ? 'select' : null;
    const pinned = (pin: 'select' | 'link', head: boolean) =>
        cn(
            head ? 'z-30' : PINNED_BODY,
            'sticky',
            leftEdge === pin && (head ? HEAD_EDGE : BODY_EDGE),
            pin === 'select' && 'left-0',
        );
    const linkLeft = selectable ? scroll.pinLeft : 0;

    return (
        <div className="relative overflow-hidden rounded-lg border">
            <div
                ref={scrollRef}
                // Inertia resets this box on a new page (Next, page links), keeps it for `preserveScroll`
                // visits (filters, sort) and restores it on Back, as it does the window.
                scroll-region=""
                className="overflow-auto"
                style={{ maxHeight: scroll.maxHeight ?? undefined, scrollPaddingTop: scroll.headerHeight }}
            >
                <table data-slot="table" className="w-full caption-bottom text-sm">
                    <TableHeader className="[&_tr]:border-b-0">
                        {/* No hover or open-menu tint: the pinned header cells' solid background would show as squares. */}
                        <TableRow className="hover:bg-transparent has-aria-expanded:bg-transparent">
                            {selectable && (
                                <TableHead data-pin="select" className={cn(HEAD, 'w-8', pinned('select', true))}>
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
                            {shown.map((column) => {
                                const isLink = column.key === linkKey;
                                return (
                                    <TableHead
                                        key={column.key}
                                        data-pin={isLink ? 'link' : undefined}
                                        className={cn(HEAD, column.className, isLink && pinned('link', true))}
                                        style={isLink ? { left: linkLeft } : undefined}
                                        aria-sort={sortState(sort, column.sort)}
                                    >
                                        {column.sort && onSort ? (
                                            <button
                                                type="button"
                                                className={cn(
                                                    '-mx-1 inline-flex items-center gap-1 rounded px-1 transition-colors hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none',
                                                    sortState(sort, column.sort) !== 'none' && 'text-foreground',
                                                )}
                                                onClick={() => onSort(column.sort!)}
                                            >
                                                {column.label}
                                                <SortIcon sort={sort} column={column.sort} />
                                            </button>
                                        ) : (
                                            column.label
                                        )}
                                    </TableHead>
                                );
                            })}
                            {chooser && (
                                // Pinned to the right edge so it stays reachable while the table scrolls sideways.
                                // Menu clicks bubble through React from the portal: stop them here in case an
                                // ancestor ever handles clicks.
                                <TableHead
                                    className={cn(
                                        HEAD,
                                        'right-0 z-30 w-10 px-1 text-right',
                                        scroll.right ? CHOOSER_SHADOW : CHOOSER_EDGE,
                                    )}
                                    onClick={(event) => event.stopPropagation()}
                                >
                                    <ColumnChooser
                                        columns={hideable}
                                        shown={new Set(shown.map((column) => column.key))}
                                        onChange={(key, show) =>
                                            chooseColumns(withColumnChange(columns, changes, key, show))
                                        }
                                        changed={hasOfferedChanges(columns, changes)}
                                        onReset={() => chooseColumns(withoutOfferedChanges(columns, changes))}
                                    />
                                </TableHead>
                            )}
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
                                            {/* Pinned left, so the group's name stays in view while the table scrolls sideways. */}
                                            <button
                                                type="button"
                                                className="sticky left-2 inline-flex items-center gap-1.5 rounded px-1 font-medium focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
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
                                                    <span className="font-normal text-muted-foreground tabular-nums">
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
                                    className="group/row cursor-pointer"
                                    data-state={selected?.includes(row.id) ? 'selected' : undefined}
                                    onClick={(event) => open(event, row)}
                                >
                                    {selectable && (
                                        <TableCell
                                            className={pinned('select', false)}
                                            onClick={(event) => event.stopPropagation()}
                                        >
                                            <Checkbox
                                                aria-label={`Select ${rowLabel ? rowLabel(row) : `row ${row.id}`}`}
                                                checked={selected.includes(row.id)}
                                                onCheckedChange={(checked) => toggle(row.id, checked)}
                                            />
                                        </TableCell>
                                    )}
                                    {shown.map((column) => {
                                        const isLink = column.key === linkKey;
                                        return (
                                            <TableCell
                                                key={column.key}
                                                className={cn(column.className, isLink && pinned('link', false))}
                                                style={isLink ? { left: linkLeft } : undefined}
                                            >
                                                {isLink ? (
                                                    // Capped, so the pinned column always leaves room to scroll the others.
                                                    <Link
                                                        href={href(row)}
                                                        className="block max-w-[min(50vw,24rem)] overflow-hidden text-ellipsis hover:underline"
                                                        onMouseEnter={(event) =>
                                                            showCutLabel(event.currentTarget, rowLabel?.(row))
                                                        }
                                                    >
                                                        {column.cell(row)}
                                                    </Link>
                                                ) : (
                                                    column.cell(row)
                                                )}
                                            </TableCell>
                                        );
                                    })}
                                    {chooser && <TableCell />}
                                </TableRow>
                            );
                        })}
                    </TableBody>
                </table>
            </div>
            {scroll.left && leftEdge === null && (
                <div
                    aria-hidden
                    className={cn(SHADOW, 'left-0 bg-linear-to-r')}
                    style={{ bottom: scroll.scrollbarBottom }}
                />
            )}
            {scroll.right && (
                <div
                    aria-hidden
                    className={cn(SHADOW, 'bg-linear-to-l')}
                    style={{
                        top: chooser ? scroll.headerHeight : 0,
                        right: scroll.scrollbarRight,
                        bottom: scroll.scrollbarBottom,
                    }}
                />
            )}
        </div>
    );
}

/** A link cut by its column's width gets the full label as a tooltip; an uncut one gets none. */
function showCutLabel(link: HTMLElement, label: string | undefined) {
    if (link.scrollWidth > link.clientWidth) {
        link.title = label ?? link.textContent?.trim() ?? '';
    } else {
        link.removeAttribute('title');
    }
}

/**
 * The user's column changes for this list, kept in the browser per user and list name (the same in
 * every company). Read in the initializer, so the first render already shows the chosen columns.
 */
function useColumnChanges(name: string): [ColumnChanges, (changes: ColumnChanges) => void] {
    const userId = usePage<SharedProps>().props.auth.user?.id;
    const key = userId === undefined ? null : listColumnsKey(userId, name);
    const [stored, setStored] = useState(() => ({ key, changes: readColumnChanges(browserStorage(), key) }));
    let changes = stored.changes;
    if (stored.key !== key) {
        // Another user or list without a remount: read its choice once and keep it.
        changes = readColumnChanges(browserStorage(), key);
        setStored({ key, changes });
    }

    const choose = (next: ColumnChanges) => {
        storeColumnChanges(browserStorage(), key, next);
        setStored({ key, changes: next });
    };
    return [changes, choose];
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
