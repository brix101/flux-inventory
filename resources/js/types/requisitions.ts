/**
 * Requisitions (Sprint 17): a company's request for stock, approved like a purchase order (no
 * amount, no limit) and turned into draft POs, one per supplier. Quantities are strings with 3
 * decimals in the line's unit; format them with `formatQuantity`. Requisitions carry no prices.
 */

import type { PickedRecord } from '@/types/purchasing';

/** `models::RequisitionState`: draft → to approve → approved → ordered, or cancelled (ordered and cancelled are final). */
export type RequisitionState = 'draft' | 'to_approve' | 'approved' | 'ordered' | 'cancelled';

/** A purchase order as a link: the requisition page's "Ordered" fact, the PO page's "From REQ2600003". */
export interface RequisitionPoLink {
    id: number;
    /** `PO2600001`. */
    number: string;
}

/** A requisition as a link (`requisitions/{id}`). */
export interface RequisitionLink {
    id: number;
    /** `REQ2600001`. */
    number: string;
}

/**
 * A line as the form sends it. `id` is null for a new line; an id from another requisition is
 * refused. `supplier_id` is sent only by users with `suppliers:view` (an absent field is kept).
 */
export interface RequisitionLineForm {
    id: number | null;
    product_id: number | null;
    quantity: string;
    unit_id: number | null;
    supplier_id?: number | null;
    note: string;
}

/** One line on the requisition page. */
export interface RequisitionPageLine {
    id: number;
    position: number;
    /** "[SKU] Name" (`productLabel`). */
    product: PickedRecord;
    /** 3 decimals, in `unitId`. */
    quantity: string;
    unitId: number;
    /** The product's unit category: the unit picker offers its units. */
    unitCategoryId: number;
    /** Absent without `suppliers:view`; `null` when none is picked yet. */
    supplier?: PickedRecord | null;
    note: string | null;
    /** The PO this line became, once ordered; absent without `purchase-orders:view`. */
    purchaseOrder?: RequisitionPoLink | null;
}

/** A requisition as its page shows it. */
export interface RequisitionPageRequisition {
    id: number;
    number: string;
    state: RequisitionState;
    /** What the page shows of it: Save sends it back, and a newer one on the server refuses the save. */
    version: string;
    neededBy: string | null;
    /** The purpose ("Purpose" on the page and in History; stored as `reason`). */
    reason: string | null;
    createdBy: string | null;
    createdAt: string;
    approvedAt: string | null;
    orderedBy: string | null;
    orderedAt: string | null;
    cancelledBy: string | null;
    cancelledAt: string | null;
    cancelReason: string | null;
    /** The POs Create purchase orders made from it, oldest first; absent without `purchase-orders:view`. */
    purchaseOrders?: RequisitionPoLink[];
    lines: RequisitionPageLine[];
}

/** What the requisition page lets the user do. */
export interface RequisitionAbilities {
    create: boolean;
    edit: boolean;
    cancel: boolean;
    /** Change an approved line's supplier, and Create purchase orders with `purchase-orders:create` too. */
    fulfill: boolean;
    /** Create purchase orders on an approved requisition (`requisitions:fulfill` and `purchase-orders:create`). */
    order: boolean;
}

/** A row of the Requisitions list. */
export interface RequisitionListRow {
    id: number;
    number: string;
    state: RequisitionState;
    neededBy: string | null;
    /** The purpose (stored as `reason`). */
    reason: string | null;
    /** How many lines it has. */
    lines: number;
    /** `null`: the creator's account was removed. */
    createdBy: string | null;
    createdAt: string;
    /** The POs made from it, oldest first; absent without `purchase-orders:view`. */
    purchaseOrders?: RequisitionPoLink[];
    /** The row's group when the list is grouped: its state key. */
    groupKey?: string;
}

/** The Requisitions list's query, in the URL. */
export type RequisitionListFilters = {
    search: string | null;
    state: RequisitionState | null;
    product: number | null;
    /** Needed on or after this day (`YYYY-MM-DD`). */
    from: string | null;
    /** Needed on or before this day (`YYYY-MM-DD`). */
    to: string | null;
    to_approve: '1' | null;
    /** `1`: requests this user could decide now. */
    waiting_for_me: '1' | null;
    sort: string | null;
    group_by: 'state' | null;
    per_page: number | null;
};
