import type { ReactNode } from 'react';

/** Values of a list's query string: search, filters, sort and page. */
export type ListQuery = Record<string, string | number | null | undefined>;

/** A `simple_paginate` page from the server: Previous/Next only, no total. */
export interface SimplePage<T> {
    data: T[];
    current_page: number;
    per_page: number;
    from: number | null;
    to: number | null;
    prev_page_url: string | null;
    next_page_url: string | null;
}

/** A `cursor_paginate` page from the server. */
export interface CursorPage<T> {
    data: T[];
    per_page: number;
    prev_page_url: string | null;
    next_page_url: string | null;
}

export interface FilterOption {
    value: string;
    label: string;
}

/** One filter a list offers under "+ Filter". */
export type FilterDefinition =
    | { type: 'select'; key: string; label: string; options: FilterOption[] }
    | { type: 'date-range'; key: string; label: string; fromKey: string; toKey: string };

export interface Column<T> {
    key: string;
    label: string;
    /** The `sort` value for this column (`name` sorts `name`, then `-name`). */
    sort?: string;
    className?: string;
    cell: (row: T) => ReactNode;
}
