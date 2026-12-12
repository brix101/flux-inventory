/**
 * Receiving (Sprint 15): the Receive page, receipts and the Receipts list. Quantities are strings
 * with 3 decimals, in the PO line's unit unless named "stock"; format them with `formatQuantity`.
 * Receipts carry no prices or costs.
 */

/** A receipt as a link: the PO page's Receipts fact, a stock move's Document. */
export interface ReceiptLink {
    id: number;
    /** `RCPT2600001`. */
    number: string;
    receivedAt: string;
}

/** One PO line on the Receive page (`receipts::create`). */
export interface ReceiveLine {
    /** The PO line's id: what the form sends back. */
    id: number;
    /** "[SKU] Name" (`productLabel`). */
    product: string;
    /** A Service: received with no stock ("Service: no stock"). */
    isService: boolean;
    ordered: string;
    received: string;
    /** Ordered − received, never below 0: what Receive all fills in. */
    remaining: string;
    /** The most this line may have received in all, with the company's tolerance (`purchasing::receipt_cap`): the hint's title. */
    maximum: string;
    /** Maximum − received, never below 0: the most this receipt may take ("Up to 2 kg"). */
    receivable: string;
    unitName: string;
}

/** The PO the Receive page receives against. */
export interface ReceiveOrder {
    id: number;
    number: string;
    supplier: string;
    lines: ReceiveLine[];
}

/** A location the Receive page may pick: active, this company's ("WH/Stock"). */
export interface ReceiveLocation {
    id: number;
    name: string;
}

/** One line of the Receive form (`receipts::ReceiptLineForm`). */
export interface ReceiptFormLine {
    id: number;
    /** `null` when left empty: the line isn't received. */
    quantity: string | null;
    /** What the page showed as already received (`ReceiveLine.received`): a stale page is refused. */
    received: string;
}

/** The Receive form (`receipts::ReceiptForm`); a line left empty or 0 isn't received. */
export interface ReceiptFormData {
    location_id: number | null;
    supplier_reference: string;
    notes: string;
    /** Every PO line in page order. */
    lines: ReceiptFormLine[];
}

/** One line on the read-only receipt page. */
export interface ReceiptPageLine {
    id: number;
    product: string;
    quantity: string;
    unitName: string;
    /** In the stock unit ("= 500 pcs"); `null` for a Service. */
    stockQuantity: string | null;
    stockUnitName: string | null;
}

/** A receipt as its page shows it (`receipts::show`). */
export interface ReceiptPageReceipt {
    id: number;
    number: string;
    purchaseOrder: { id: number; number: string };
    supplier: string;
    location: string;
    receivedAt: string;
    /** `null`: received by an account since removed: shown as "Removed user". */
    receivedBy: string | null;
    supplierReference: string | null;
    notes: string | null;
    lines: ReceiptPageLine[];
}

/** A row of Purchase → Receipts. */
export interface ReceiptListRow {
    id: number;
    number: string;
    purchaseOrder: { id: number; number: string };
    supplier: string;
    receivedAt: string;
    location: string;
    receivedBy: string | null;
    /** The row's group when the list is grouped: its supplier or location id. */
    groupKey?: string;
}

/** Purchase → Receipts' query, in the URL. */
export type ReceiptListFilters = {
    search: string | null;
    supplier: number | null;
    location: number | null;
    product: number | null;
    from: string | null;
    to: string | null;
    sort: string | null;
    group_by: 'supplier' | 'location' | null;
    per_page: number | null;
};
