/** Settings → Company's Products card (`ProductNumbering` in `handlers/settings/company.rs`). */
export interface ProductNumbering {
    /** The saved prefix pattern, such as `P{yy}`. */
    skuPrefix: string;
    /** The saved digits, 1 to 10. */
    skuPadding: number;
    /** The next number for today's filled-in prefix. */
    nextSkuNumber: number;
    /** The next SKU, such as `P2600042`; another save may take it first. */
    nextSku: string;
    /** The pattern every company starts with (`P{yy}`). */
    defaultSkuPrefix: string;
    /** The other companies whose saved pattern fills in the same prefix today (names only): they share the counter. */
    sharedWith: string[];
}
