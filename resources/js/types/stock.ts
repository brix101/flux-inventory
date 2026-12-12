/** Stock (Sprint 8). Quantities arrive as strings with 3 decimals, in the product's stock unit; costs with 4 and values with 2. */

export type MoveKind = 'receipt' | 'adjustment' | 'transfer';

export type AdjustmentReason = 'stock_count' | 'damaged' | 'lost_or_stolen' | 'expired' | 'scrap' | 'found' | 'other';

/** A row of the Stock list: one product at one location. */
export interface StockRow {
    /** The stock level's id. */
    id: number;
    productId: number;
    product: string;
    sku: string;
    locationId: number;
    /** "WH/Shelf A". */
    location: string;
    onHand: string;
    reserved: string;
    /** On hand − reserved. */
    available: string;
    unit: string;
    /** On hand × average cost; only for people who see costs. */
    value?: string;
    /** The row's group when the list is grouped: its location or product id. */
    groupKey?: string;
}

/** A row of the Moves list, newest first. */
export interface MoveRow {
    id: number;
    createdAt: string;
    productId: number;
    product: string;
    sku: string;
    /** `null`: it came into the company's stock. */
    from: string | null;
    /** `null`: it left the company's stock. */
    to: string | null;
    quantity: string;
    unit: string;
    kind: MoveKind;
    reason: AdjustmentReason | null;
    note: string | null;
    userName: string | null;
    /** The document it came from (a receipt's `RCPT2600001`); empty for manual moves. */
    document: string | null;
    /** The document's page; only for people who may open it (a receipt: `purchase-orders:view`). */
    documentUrl?: string;
    /** Per stock unit; only for people who see costs. */
    unitCost?: string;
}

/** One of the company's locations; the dialogs offer only the active ones. */
export interface StockLocation {
    id: number;
    /** "WH/Shelf A". */
    name: string;
    isMain: boolean;
    active: boolean;
}

/** A unit Receive may take, when it is in the product's unit category. */
export interface StockUnit {
    id: number;
    name: string;
    unitCategoryId: number;
}

/** A Stocked product from `/products/search?stocked=1`, with what the dialogs need of its units. */
export interface StockProduct {
    value: number;
    label: string;
    description?: string;
    unitCategoryId: number;
    stockUnitId: number;
    stockUnit: string;
    /** The unit Receive starts with: this company's purchase unit, else the product's. */
    purchaseUnitId: number;
}

/** What the Stock page's operations may do. */
export interface StockAbilities {
    receive: boolean;
    adjust: boolean;
    transfer: boolean;
    /** Typing a receipt's unit price (`products:edit`). */
    setCost: boolean;
}

/** What a row's action fills in: its product and location. */
export interface StockPreset {
    product: { value: number; label: string; description?: string } | null;
    locationId: number | null;
    /** The row's stock unit, shown when the stock search no longer lists the product (archived or hidden here). */
    unit: string | null;
}
