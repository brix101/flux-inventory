/**
 * Purchasing (Sprint 14): supplier prices, purchase orders and approvals. Amounts, prices and
 * quantities are strings (amounts 2 decimals, prices 4, quantities 3); format them with
 * `formatMoney` and `formatQuantity`, never add them up here: the server calculates every total.
 */

import type { CompanyName } from '@/types/catalog';
import type { ReceiptLink } from '@/types/receiving';

/** `models::PoState`; draft → to approve → approved → partially received → received, or cancelled. */
export type PoState = 'draft' | 'to_approve' | 'approved' | 'partially_received' | 'received' | 'cancelled';

/** `models::ApprovalState`. */
export type ApprovalState = 'open' | 'approved' | 'refused' | 'withdrawn';

/**
 * A supplier's price for a product (the product page's Purchase tab, `suppliers:view`). Shared by
 * every company; `ownerCompany` is a label. `usedBy` lists the other companies with a PO line for
 * the product from this supplier ("Beta Trading also buys this").
 */
export interface SupplierPriceRow {
    id: number;
    supplier: { id: number; name: string };
    supplierCode: string | null;
    unitId: number;
    unitName: string;
    /** Per unit, 4 decimals, in `currency` (never converted). */
    price: string;
    currency: string;
    /** In the unit; a hint only. */
    minQuantity: string | null;
    leadTimeDays: number | null;
    ownerCompany: CompanyName;
    usedBy: CompanyName[];
}

/** What a new PO line fills in (`purchasing::LineDefaults`, `purchase_order_line_defaults`). */
export interface LineDefaults {
    unitId: number;
    supplierCode: string | null;
    /** Only from a supplier price in the company's currency. */
    unitPrice: string | null;
    /** The supplier price's minimum in `unitId`, for the "Minimum 100 Box" note. */
    minQuantity: string | null;
    leadTimeDays: number | null;
}

/**
 * A line as the form sends it: no totals (the server ignores any). `id` is null for a new line;
 * an id from another PO is refused.
 */
export interface PurchaseOrderLineForm {
    id: number | null;
    product_id: number | null;
    quantity: string;
    unit_id: number | null;
    unit_price: string;
}

/**
 * One reason a document needs approving, already worded for the viewer by the server: "Over your
 * limit of 50,000.00" to the requester, "Over Dana Lim's limit" to others (the figure only for those
 * who manage groups).
 */
export interface ApprovalReason {
    code: string;
    text: string;
}

/** A document's current approval request, open or decided. */
export interface Approval {
    id: number;
    state: ApprovalState;
    reasons: ApprovalReason[];
    /** The amount checked, 2 decimals, in the company's currency; absent for requisitions (no amount). */
    amount?: string;
    requestedBy: string | null;
    requestedAt: string;
    requestNote: string | null;
    approver: { id: number; name: string } | null;
    decidedBy: string | null;
    decidedAt: string | null;
    /** The refusal's reason, shown on the draft until it's requested again. */
    decisionNote: string | null;
}

/** The live totals preview (`POST /{company}/purchase-orders/totals`): the same calculation as Save. */
export interface PurchaseOrderTotals {
    /** Each line's total, in the order sent. */
    lines: string[];
    untaxedTotal: string;
    total: string;
}

/** A row of the Purchase orders list (`purchase_order_list::PurchaseOrderRow`). */
export interface PurchaseOrderListRow {
    id: number;
    number: string;
    supplier: string;
    createdAt: string;
    expectedDate: string | null;
    state: PoState;
    total: string;
    /** `null`: the creator's account was removed. */
    createdBy: string | null;
    /** Approved or partially received and past its company-local expected date (Sprint 15). */
    late: boolean;
    /** The row's group when the list is grouped: its state key or supplier id. */
    groupKey?: string;
}

/** The Purchase orders list's query, in the URL (`PurchaseOrderListQuery`). */
export type PurchaseOrderListFilters = {
    search: string | null;
    state: PoState | null;
    supplier: number | null;
    product: number | null;
    to_approve: '1' | null;
    /** `1`: requests this user could decide now. */
    waiting_for_me: '1' | null;
    /** `1`: approved or partially received POs past their expected date. */
    late: '1' | null;
    sort: string | null;
    group_by: 'state' | 'supplier' | null;
    per_page: number | null;
};

/** The Purchase tab's Add and Edit dialog (`supplier_prices::SupplierPriceForm`, form `supplier_price`). */
export interface SupplierPriceData {
    supplier_id: number | null;
    supplier_code: string;
    /** `null`: the product's purchase unit. */
    unit_id: number | null;
    price: string;
    currency: string;
    min_quantity: string;
    lead_time_days: string;
    /** Sent only by a super admin. */
    owner_company_id: number | null;
}

/** A document type approvals serve (`approvals::Rules::record_type`); quotations later. */
export type ApprovableType = 'purchase_order' | 'requisition';

/**
 * The approval bar's data for the viewer (`approvals::Bar`): the current approval and what the
 * viewer may do. The server checks every step again.
 */
export interface ApprovalBarData {
    approval: Approval | null;
    /** The viewer asked for the open request. */
    requestedByMe: boolean;
    /** On a draft: Approve at once. */
    canApprove: boolean;
    /** On a draft the viewer can't approve: Request approval. */
    canRequest: boolean;
    /** On a waiting document: Approve. */
    canDecide: boolean;
    /** On a waiting document: Refuse (requisitions: `requisitions:reject`; POs: as `canDecide`). */
    canRefuse: boolean;
    canWithdraw: boolean;
    /** Why the viewer can't approve the draft at once, in their words. */
    reasons: ApprovalReason[];
    /** Why the draft can't go for approval yet ("Add a line first."), for those who could take a step. */
    notReady: string | null;
    /** The document's version the page shows, sent with Approve or Request approval (`version`). */
    version: string;
}

/** Someone Request approval may pick (`GET /{company}/approvers`). */
export interface Approver {
    id: number;
    name: string;
}

/** A record picker's chosen record, as the PO page sends the supplier and each line's product. */
export interface PickedRecord {
    value: number;
    label: string;
}

/** One line on the PO page (`purchase_orders::LineDetail`). */
export interface PoPageLine {
    id: number;
    position: number;
    product: PickedRecord;
    description: string;
    supplierCode: string | null;
    /** 3 decimals, in `unitId`. */
    quantity: string;
    unitId: number;
    /** The product's unit category: the unit picker offers its units. */
    unitCategoryId: number;
    /** 4 decimals, in the company's currency. */
    unitPrice: string;
    /** Calculated by the server. */
    lineTotal: string;
    receivedQuantity: string;
}

/** A purchase order as its page shows it (`purchase_orders::OrderDetail`). */
export interface PoPageOrder {
    id: number;
    number: string;
    supplier: PickedRecord;
    state: PoState;
    expectedDate: string | null;
    notes: string | null;
    untaxedTotal: string;
    total: string;
    createdBy: string | null;
    createdAt: string;
    approvedAt: string | null;
    cancelledBy: string | null;
    cancelledAt: string | null;
    cancelReason: string | null;
    /** No backorder (Sprint 15): who closed it, and when. */
    closedBy?: string | null;
    closedAt?: string | null;
    /** Days past the company-local expected date, `null` when not late ("Late by 3 days", Sprint 15). */
    lateDays?: number | null;
    /** The PO has been approved: the lines show the Received column from then on (Sprint 15). */
    received?: boolean;
    /** Its receipts, oldest first (the Receipts fact, Sprint 15). */
    receipts?: ReceiptLink[];
    /** What No backorder gives up, by line; empty unless partially received (Sprint 15). */
    backorder?: PoBackorderLine[];
    lines: PoPageLine[];
}

/** What is still to come on a partially received PO's line, in the line's unit: "4 Box of 100 Hex bolt M8". */
export interface PoBackorderLine {
    /** The product's name as the line stored it. */
    product: string;
    /** 3 decimals. */
    quantity: string;
    unitName: string;
}

/** A unit the lines' unit pickers may offer. */
export interface PoUnit {
    id: number;
    name: string;
    unitCategoryId: number;
}

/** What the PO page lets the user do (`purchase_orders::Abilities`). */
export interface PoAbilities {
    create: boolean;
    edit: boolean;
    cancel: boolean;
    /** Receive (`purchase-orders:receive`) on an approved or partially received PO (Sprint 15). */
    receive?: boolean;
}

/** A new line's fill-in (`purchase_order_line_defaults`): the defaults plus the product's name and unit category. */
export interface PoLineDefaults extends LineDefaults {
    description: string;
    unitCategoryId: number;
}

/** The live totals preview; a line Save would refuse has `null`, and so has a total too large to save. */
export interface PoTotalsPreview {
    lines: (string | null)[];
    untaxedTotal: string | null;
    total: string | null;
}
