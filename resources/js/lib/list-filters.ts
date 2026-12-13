import type { FilterDefinition, FilterOption, ListQuery } from '@/types/list';

/** A query value as text: '' for an absent one. */
export function queryText(value: ListQuery[string]): string {
    return value === null || value === undefined ? '' : String(value);
}

/** The query keys a filter sets: its own key, or the two ends of a date range. */
export function filterKeys(filter: FilterDefinition): string[] {
    return filter.type === 'date-range' ? [filter.fromKey, filter.toKey] : [filter.key];
}

/** Whether the list's query uses the filter: it shows as a chip instead of under "+ Filter". */
export function isFilterActive(filter: FilterDefinition, query: ListQuery): boolean {
    return filterKeys(filter).some((key) => queryText(query[key]) !== '');
}

/** Whether "+ Filter" may offer the filter: a record filter only with its search (the permission to search). */
export function isFilterOffered(filter: FilterDefinition): boolean {
    return filter.type !== 'record' || filter.searchUrl !== undefined;
}

/** The changes that remove the filter from the query (its chip's ×). */
export function clearFilter(filter: FilterDefinition): ListQuery {
    return Object.fromEntries(filterKeys(filter).map((key) => [key, null]));
}

/**
 * The chip's value: an option's label, the record's label from the server, or the dates. A value
 * the page has no label for shows as it is, or as `#id` for a record.
 */
export function chipValue(filter: FilterDefinition, query: ListQuery): string {
    if (filter.type === 'select') {
        const value = queryText(query[filter.key]);
        return filter.options.find((option) => option.value === value)?.label ?? value;
    }
    if (filter.type === 'record') {
        const value = queryText(query[filter.key]);
        return filter.selected?.value === value ? filter.selected.label : `#${value}`;
    }
    const from = queryText(query[filter.fromKey]);
    const to = queryText(query[filter.toKey]);
    if (from && to) return `${from} – ${to}`;
    return from ? `from ${from}` : `until ${to}`;
}

/**
 * The Product filter of a list (`?product=`), to spread into its filters: searched in the shared
 * catalog, archived and hidden-here products too, offered to people who may view products. Without
 * that permission it still shows the chip of a product the URL already carries (a link from the
 * product page), and is left out otherwise.
 */
export function productRecordFilter(
    companyCode: string,
    selected: FilterOption | null,
    canSearch: boolean,
): FilterDefinition[] {
    const filter: FilterDefinition = { type: 'record', key: 'product', label: 'Product', selected };
    if (canSearch) return [{ ...filter, searchUrl: `/${companyCode}/products/search?archived=1` }];
    return selected === null ? [] : [filter];
}
