/** The shared product catalog (Sprint 5). Decimals arrive as strings and keep their scale. */

export type ProductType = 'stocked' | 'service';

export type ProductStatus = 'active' | 'hidden' | 'archived';

/** Where the price used in a company comes from: its own price here, or the shared one. */
export type PriceSource = 'company' | 'shared';

/** A company, by name, such as a product's owner or another company using it. */
export interface CompanyName {
    id: number;
    name: string;
}

/**
 * A row of the products list. `salePrice` is the price used here, per stock unit: this
 * company's price here, else the shared price when it's in this company's currency.
 */
export interface ProductRow {
    id: number;
    name: string;
    sku: string;
    barcode: string | null;
    categoryPath: string | null;
    type: ProductType;
    stockUnit: string;
    salePrice: string | null;
    priceSource: PriceSource | null;
    status: ProductStatus;
    /** The owning company's name. */
    owner: string;
    /** This company's reorder level (3 decimals), or `null` when none is set here. */
    reorderLevel: string | null;
    /**
     * This company's average cost (4 decimals; `"0.0000"` without settings here). Left out for
     * people without `products:edit` in the company.
     */
    averageCost?: string;
    /** The 96 px picture, or `null` when the product has none (React shows a placeholder). */
    imageUrl: string | null;
    /** The row's group when the list is grouped: a category id, `"none"`, or the type. */
    groupKey?: string;
}

/**
 * What Duplicate copies into the new-product form (`?from=`): never the SKU (a new product gets
 * the next automatic one when saved), barcode, image or a company's own settings; the shared
 * price only when it is in this company's currency.
 */
export interface ProductCopy {
    name: string;
    type: ProductType;
    categoryId: number | null;
    unitCategoryId: number;
    stockUnitId: number;
    purchaseUnitId: number;
    description: string | null;
    salePrice: string | null;
}

/**
 * The fields every company shares. `salePrice` is the shared price per stock unit, in
 * `priceCurrency`. `usedBy` lists the other companies with settings for it (never this one).
 */
export interface ProductDetail {
    id: number;
    name: string;
    sku: string;
    barcode: string | null;
    categoryId: number | null;
    type: ProductType;
    stockUnitId: number;
    purchaseUnitId: number;
    description: string | null;
    active: boolean;
    ownerCompany: CompanyName;
    salePrice: string | null;
    priceCurrency: string | null;
    usedBy: CompanyName[];
    /** The 512 px picture shown now, or `null` when there's none. */
    imageUrl: string | null;
    /** An upload is still being optimized; `imageUrl` stays the previous picture until it's done. */
    imagePending: boolean;
}

/**
 * This company's settings for a product (the defaults when it has no row yet). `salePrice` is the
 * "Sale price here" override. `averageCost` is left out for people without `products:edit` in
 * the company.
 */
export interface CompanySettings {
    active: boolean;
    averageCost?: string;
    salePrice: string | null;
    reorderLevel: string | null;
    purchaseUnitId: number | null;
    /** The company has stock moves of the product, so only moves change its average cost; always false without `averageCost`. */
    averageCostLocked: boolean;
}

/**
 * The product page's stock buttons, in the stock unit across this company's locations. Left out
 * on a Service; each quantity is left out without its list's view permission. Later sprints add
 * Purchased, Sold and Used in.
 */
export interface StockSummary {
    /** `stock-levels:view`; opens the Stock list filtered to the product. */
    onHand?: string;
    /** On hand − reserved + still to receive; `stock-movements:view`; opens the Moves list. */
    forecast?: string;
    /** On this company's POs approved in the last 12 months, not cancelled; `purchase-orders:view`; opens the PO list. */
    purchased?: string;
    unit: string;
}

/**
 * The price used here less this company's average cost, per stock unit, before tax: `amount` at 4
 * decimals and `percent` of the price at 1. `null` without a price here, at a price of 0, or
 * without a cost; left out without `products:edit`.
 */
export interface Margin {
    amount: string;
    percent: string;
}

export interface UnitOption {
    id: number;
    name: string;
    unitCategoryId: number;
    unitCategoryName: string;
    factor: string;
    isReference: boolean;
}

/** A row of the units list; `groupKey` is the unit category's id when grouped by it. */
export interface UnitRow extends UnitOption {
    groupKey?: string;
}

/** A category for a picker; the label is its path ("Hardware / Fasteners"). */
export interface CategoryOption {
    value: string;
    label: string;
}

/** What the current user may do on the product page. */
export interface ProductAbilities {
    create: boolean;
    editCatalog: boolean;
    editSettings: boolean;
    hide: boolean;
    /** Super admins only. */
    changeOwner: boolean;
}
