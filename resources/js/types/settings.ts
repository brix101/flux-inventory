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

/** One row of Settings → Company's Document numbers card (`numbering::DocumentNumbering`). */
export interface DocumentNumbering {
    /** The document type's code, such as `PO`. */
    code: string;
    /** What the card calls the type, such as "Purchase orders". */
    label: string;
    /** The saved prefix pattern, such as `PO{yy}`. */
    prefix: string;
    /** The saved digits, 1 to 10. */
    padding: number;
    /** The next number for today's filled-in prefix. */
    nextNumber: number;
    /** The next document's number, such as `PO2600042`; another save may take it first. */
    next: string;
}

/** Settings → Company's Receiving card (`Receiving` in `handlers/settings/company.rs`). */
export interface Receiving {
    /** The over-receipt tolerance in percent, with its 2 decimals: `"2.00"`. */
    receiptTolerance: string;
}
