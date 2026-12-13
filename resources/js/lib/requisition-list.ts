import type { RequisitionListFilters, RequisitionState } from '@/types/requisitions';

/**
 * The dot beside each state's label on the Requisitions list, in theme colours only, as the PO list
 * does: muted for a draft, a hollow accent while waiting for approval, the accent once approved,
 * settled grey once ordered, red when cancelled.
 */
export const REQUISITION_STATE_DOTS: Record<RequisitionState, string> = {
    draft: 'bg-muted-foreground/40',
    to_approve: 'ring-1 ring-primary ring-inset',
    approved: 'bg-primary',
    ordered: 'bg-foreground/60',
    cancelled: 'bg-destructive/70',
};

/** The filters the list's "Clear filters" empties: everything but the sort, Group by and page size. */
export const REQUISITION_FILTER_KEYS = [
    'search',
    'state',
    'product',
    'from',
    'to',
    'to_approve',
    'waiting_for_me',
] as const satisfies readonly (keyof RequisitionListFilters)[];

/** Whether any filter or a search narrows the list (the empty state then offers Clear filters). */
export function requisitionListFiltered(filters: Partial<RequisitionListFilters>): boolean {
    return REQUISITION_FILTER_KEYS.some((key) => {
        const value = filters[key];

        return value !== null && value !== undefined && value !== '';
    });
}

/** The query that clears every filter, keeping the sort, Group by and page size. */
export function clearedRequisitionFilters(): Record<(typeof REQUISITION_FILTER_KEYS)[number], null> {
    return Object.fromEntries(REQUISITION_FILTER_KEYS.map((key) => [key, null])) as Record<
        (typeof REQUISITION_FILTER_KEYS)[number],
        null
    >;
}
