/**
 * Taxes (Sprint 17): each company's own taxes (Settings → Taxes), a product's default sales and
 * purchase tax per company, and the tax on PO lines. Rates and amounts are strings from the
 * server (rates with 2 decimals, amounts with 2); React never does tax arithmetic: the server's
 * `taxes::totals` gives every line amount, total and breakdown row.
 */

/** A tax on Settings → Taxes and its page. */
export interface Tax {
    id: number;
    /** Up to 64 characters, unique in the company ignoring case: "VAT 12%". */
    name: string;
    /** In percent, 0 to 100: "12.00". */
    rate: string;
    /** The line's price already holds the tax. */
    includedInPrice: boolean;
    /** Archived taxes stay on the lines that use them but can't be picked for new ones. */
    active: boolean;
    /** The company's default for sales lines when the product has none (one per company). */
    defaultSales: boolean;
    /** The company's default for PO lines when the product has none (one per company). */
    defaultPurchases: boolean;
    /** Used on a line: its rate and included flag can't change, and it can't be deleted. */
    inUse: boolean;
}

/** The tax form as it posts. */
export interface TaxForm {
    name: string;
    rate: string;
    included_in_price: boolean;
    active: boolean;
    default_sales: boolean;
    default_purchases: boolean;
}

/** A tax as a picker offers it (a product's default, a document line). */
export interface TaxOption {
    id: number;
    /** "VAT 12%". */
    name: string;
    rate: string;
    includedInPrice: boolean;
    /** False for an archived tax a line or product still keeps. */
    active: boolean;
}

/** A document line's amounts from the server, each with 2 decimals: `untaxed + tax = total`. */
export interface LineAmounts {
    untaxed: string;
    tax: string;
    total: string;
}

/** One row of a document's tax breakdown, "VAT 12%: 120.00" (`taxes::TaxAmount`). */
export interface TaxBreakdownRow {
    taxId: number;
    name: string;
    rate: string;
    amount: string;
}

/** A document's totals from the server (`taxes::Totals`): the footer's Untaxed, one row per tax, and Total. */
export interface TaxTotals {
    untaxed: string;
    tax: string;
    total: string;
    breakdown: TaxBreakdownRow[];
}
