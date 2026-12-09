import { router } from '@inertiajs/react';

import type { ListQuery, PageLink } from '@/types/list';

/** Parameters that only move through the list; changing anything else starts again at page one. */
const POSITION_KEYS = ['page', 'cursor'];

/**
 * The query for a list after `changes`: empty values are dropped, and a change to the search,
 * a filter or the sort resets the page (and the audit log's cursor).
 */
export function listQuery(current: ListQuery, changes: ListQuery): Record<string, string> {
    const resetsPosition = Object.keys(changes).some((key) => !POSITION_KEYS.includes(key));
    const merged: ListQuery = { ...current, ...changes };
    const query: Record<string, string> = {};

    for (const [key, value] of Object.entries(merged)) {
        if (resetsPosition && POSITION_KEYS.includes(key) && !(key in changes)) continue;
        if (value === null || value === undefined) continue;
        const text = String(value).trim();
        if (text === '') continue;
        query[key] = text;
    }

    return query;
}

/** The list's URL after `changes`, like `/alpha/settings/users?search=ana&sort=-name`. */
export function listUrl(path: string, current: ListQuery, changes: ListQuery): string {
    const search = new URLSearchParams(listQuery(current, changes)).toString();

    return search ? `${path}?${search}` : path;
}

/**
 * A record's URL from its list, carrying the list's query (search, filters, sort, Group by, page and
 * page size; page 1 is left out) so the record page's arrows and breadcrumb follow that list: `/alpha/products/7?search=bolt&page=2`.
 */
export function recordUrl(path: string, id: number, query: ListQuery): string {
    return listUrl(`${path}/${id}`, { ...query, page: Number(query.page) > 1 ? query.page : null }, {});
}

/** The list query in a URL's query string (`?search=bolt&page=2`, with or without the `?`). */
export function listQueryFromSearch(search: string): Record<string, string> {
    return Object.fromEntries(new URLSearchParams(search));
}

/**
 * The list a record page came from, with its query: on `page` when the server says which page
 * holds the record, else on the URL's own page.
 */
export function backToListUrl(path: string, search: string, page?: number): string {
    const query: ListQuery = listQueryFromSearch(search);
    if (page !== undefined) query.page = page > 1 ? page : null;

    return listUrl(path, query, {});
}

/**
 * Whether two search terms differ (the server trims them, so "ana " is "ana"). The search box sends a
 * term only when it differs from the last one sent, and copies the URL's term into itself only when
 * that differs from the last one sent: the answer to its own search mustn't overwrite what the user
 * typed since, but Clear filters and Back must.
 */
export function isDifferentSearch(term: string, lastSent: string): boolean {
    return term.trim() !== lastSent.trim();
}

/** The next sort when a column header is clicked: ascending first, then descending. */
export function nextSort(current: string | null | undefined, column: string): string {
    return current === column ? `-${column}` : column;
}

/**
 * How a list visit treats the browser history. A filter, sort or page change adds an entry, so Back
 * undoes it (the user's decision); typing in the search box replaces the entry, so every letter
 * isn't a step back.
 */
export function visitOptions(changes: ListQuery) {
    const keys = Object.keys(changes);
    const searchOnly = keys.length > 0 && keys.every((key) => key === 'search');

    return { preserveState: true, preserveScroll: true, replace: searchOnly };
}

/** Visits the list with `changes`, keeping the toolbar's state. */
export function visitList(path: string, current: ListQuery, changes: ListQuery) {
    router.get(path, listQuery(current, changes), visitOptions(changes));
}

const counts = new Intl.NumberFormat('en-US');

/** A row count for the screen, with thousands separators: `1240` is `1,240`. */
export function formatCount(count: number): string {
    return counts.format(count);
}

/** "1–50 of 1,240" for a numbered page, or `null` when the list is empty (or the page is past the end). */
export function pageRange(page: { from: number | null; to: number | null; total: number }): string | null {
    if (page.total === 0 || page.from === null || page.to === null) return null;

    return `${formatCount(page.from)}–${formatCount(page.to)} of ${formatCount(page.total)}`;
}

export type PageButton = { type: 'page'; page: number; url: string; active: boolean } | { type: 'gap'; key: string };

/**
 * The page-number buttons from a counting paginator's `links`: the first and last entries (the
 * framework's Previous/Next, with HTML labels) are dropped, a link without a URL is a gap ("…"),
 * and labels are never used: the page number comes from `page`.
 */
export function pageButtons(links: PageLink[]): PageButton[] {
    return links.slice(1, -1).map((link, index) => {
        const page = link.page ?? Number(link.label);
        if (link.url === null || !Number.isInteger(page)) return { type: 'gap', key: `gap-${index}` };
        return { type: 'page', page, url: link.url, active: link.active };
    });
}

export type GroupedItem<T> = { type: 'header'; key: string; id: string } | { type: 'row'; row: T };

/**
 * The rows of a grouped page with a header before each group's first row (whenever the group key
 * changes from the row before). Without `groupOf` the list is ungrouped and gets no headers; a row
 * whose key is undefined belongs to no group and gets none either.
 */
export function withGroupHeaders<T>(rows: T[], groupOf?: (row: T) => string | undefined): GroupedItem<T>[] {
    if (!groupOf) return rows.map((row) => ({ type: 'row', row }));

    const items: GroupedItem<T>[] = [];
    let previous: string | undefined;
    rows.forEach((row, index) => {
        const key = groupOf(row);
        if (key !== undefined && (index === 0 || key !== previous)) {
            items.push({ type: 'header', key, id: `${key}@${index}` });
        }
        items.push({ type: 'row', row });
        previous = key;
    });

    return items;
}
