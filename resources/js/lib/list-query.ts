import { router } from '@inertiajs/react';

import type { ListQuery } from '@/types/list';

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
