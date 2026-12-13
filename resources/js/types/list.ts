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
    | { type: 'date-range'; key: string; label: string; fromKey: string; toKey: string }
    | {
          /** A record picked by searching the server (`searchUrl`), such as a product of the shared catalog. */
          type: 'record';
          key: string;
          label: string;
          /** The search endpoint; leave out to show the chip without offering the picker (no permission to search). */
          searchUrl?: string;
          /** The record in the URL with its label, from the server (`list::product_filter`), so the chip names it. */
          selected: FilterOption | null;
      };

export interface Column<T> {
    /** Also names the column in the user's stored column choice: keep it stable. */
    key: string;
    /** An empty label (row actions) keeps the column out of the column chooser. */
    label: string;
    /** The `sort` value for this column (`name` sorts `name`, then `-name`). */
    sort?: string;
    className?: string;
    /** Holds the record link instead of the first column; it can't be hidden. */
    link?: boolean;
    /** Always shown: never offered in the column chooser. */
    fixed?: boolean;
    /** Starts hidden; the user can show it from the column chooser. */
    hiddenByDefault?: boolean;
    cell: (row: T) => ReactNode;
}

/** One entry of a counting paginator's `links`. A null `url` is a gap ("…"). */
export interface PageLink {
    url: string | null;
    /** The framework's label, HTML for Previous/Next (`&laquo; Previous`): never render it. */
    label: string;
    page?: number;
    active: boolean;
}

/** A `paginate` page from the server: page numbers and a total. */
export interface NumberedPage<T> extends SimplePage<T> {
    total: number;
    last_page: number;
    links: PageLink[];
}

/** A Group by header: the rows' `groupKey`, its label and its row count across every page. */
export interface GroupHeader {
    key: string;
    label: string;
    count: number;
}

/** A record's place in the list it was opened from (`list::Neighbours`), for the record page's arrows. */
export interface Neighbours {
    /** 1 for the first record of the list. */
    position: number;
    total: number;
    previousId: number | null;
    nextId: number | null;
    /** The list page holding the record. */
    page: number;
}
