/**
 * Pricelists (Sprint 17): sale prices every company shares, each with an owning company (a label)
 * and the creating company's currency for good. A rule gives a product, or All products, a fixed
 * price per stock unit or a discount off the price used here, from a minimum quantity in the
 * stock unit, optionally between two dates (both inclusive). Amounts are strings: prices with 4
 * decimals, discounts with 2, quantities with 3. React never does price arithmetic.
 */

import type { CompanyName } from '@/types/catalog';
import type { PickedRecord } from '@/types/purchasing';

/** `models::PricelistItemKind`: exactly one of the fixed price and the discount is set. */
export type PricelistRuleKind = 'fixed' | 'discount';

/** The most rules a pricelist may have (`Pricelist::MAX_ITEMS`). */
export const MAX_PRICELIST_RULES = 500;

/** The longest pricelist name (`Pricelist::MAX_NAME`). */
export const MAX_PRICELIST_NAME = 64;

/** One rule on the pricelist page. */
export interface PricelistRule {
    id: number;
    position: number;
    /** "[SKU] Name" (`productLabel`), or null for All products. */
    product: PickedRecord | null;
    /** 3 decimals, in the product's stock unit; "0.000" applies from any quantity. */
    minQuantity: string;
    kind: PricelistRuleKind;
    /** 4 decimals, in the pricelist's currency; set only when `kind` is `fixed`. */
    fixedPrice: string | null;
    /** A percentage with 2 decimals, 0 to 100; set only when `kind` is `discount`. */
    discount: string | null;
    /** `YYYY-MM-DD`, inclusive; null means no limit. */
    validFrom: string | null;
    validTo: string | null;
}

/**
 * A rule as the form sends it. `id` is null for a new rule; an id from another pricelist is
 * refused. Only the field `kind` names is read.
 */
export interface PricelistRuleForm {
    id: number | null;
    product_id: number | null;
    min_quantity: string;
    kind: PricelistRuleKind;
    fixed_price: string;
    discount: string;
    valid_from: string;
    valid_to: string;
}

/**
 * A pricelist as its page shows it. `usedBy` lists the other active companies that give it to a
 * customer (never this one), for the "also uses this pricelist" confirm.
 */
export interface PricelistDetail {
    id: number;
    name: string;
    /** ISO 4217, fixed for good. */
    currency: string;
    active: boolean;
    ownerCompany: CompanyName;
    usedBy: CompanyName[];
    rules: PricelistRule[];
}

/** One row of Sales → Pricelists. */
export interface PricelistRow {
    id: number;
    name: string;
    currency: string;
    owner: string;
    /** How many rules it has. */
    rules: number;
    active: boolean;
}

/** A pricelist a company may give a customer: active and in the company's currency. */
export interface PricelistOption {
    id: number;
    name: string;
}
