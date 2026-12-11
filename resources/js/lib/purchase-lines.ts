import type { PickedRecord, PoPageLine, PurchaseOrderLineForm } from '@/types/purchasing';

/**
 * A PO line as the lines table edits it. `lineTotal` is only what the server last calculated; it is
 * never sent back, and nothing here adds money up.
 */
export interface LineDraft {
    /** React's key: stays with the line while lines move. */
    key: string;
    /** The saved line, or `null` for a new one. */
    id: number | null;
    product: PickedRecord | null;
    quantity: string;
    unitId: number | null;
    unitCategoryId: number | null;
    unitPrice: string;
    supplierCode: string | null;
    /** The supplier price's minimum, in `unitId` at fill-in time: a hint only. */
    minQuantity: string | null;
    /** The unit `minQuantity` is in, so the hint is dropped once the unit changes. */
    minQuantityUnitId: number | null;
}

let keys = 0;

/** A fresh key for a new line. */
export function newLineKey(): string {
    keys += 1;
    return `new-${keys}`;
}

/** An empty line, waiting for its product. */
export function emptyLine(): LineDraft {
    return {
        key: newLineKey(),
        id: null,
        product: null,
        quantity: '1.000',
        unitId: null,
        unitCategoryId: null,
        unitPrice: '',
        supplierCode: null,
        minQuantity: null,
        minQuantityUnitId: null,
    };
}

/** A saved line as the table edits it. */
export function draftOf(line: PoPageLine): LineDraft {
    return {
        key: `line-${line.id}`,
        id: line.id,
        product: line.product,
        quantity: line.quantity,
        unitId: line.unitId,
        unitCategoryId: line.unitCategoryId,
        unitPrice: line.unitPrice,
        supplierCode: line.supplierCode,
        minQuantity: null,
        minQuantityUnitId: null,
    };
}

/**
 * The lines once another supplier is picked: their supplier codes and minimum hints were the old
 * supplier's, so they go (Save gives each line the new supplier's code). Prices stay as typed.
 */
export function withSupplierChanged(lines: readonly LineDraft[]): LineDraft[] {
    return lines.map((line) =>
        line.supplierCode === null && line.minQuantity === null
            ? line
            : { ...line, supplierCode: null, minQuantity: null, minQuantityUnitId: null },
    );
}

/**
 * The lines as the form sends them: no totals (the server calculates and ignores any) and no
 * description (the server keeps a saved line's, or takes the product's name).
 */
export function linesPayload(lines: readonly LineDraft[]): PurchaseOrderLineForm[] {
    return lines.map((line) => ({
        id: line.id,
        product_id: line.product?.value ?? null,
        quantity: line.quantity,
        unit_id: line.unitId,
        unit_price: line.unitPrice,
    }));
}

/** What the live totals preview needs: each line's quantity and unit price, in order. */
export function previewPayload(lines: readonly LineDraft[]): { lines: { quantity: string; unit_price: string }[] } {
    return { lines: lines.map((line) => ({ quantity: line.quantity, unit_price: line.unitPrice })) };
}

/** The lines with the one at `index` moved by `step` (−1 up, +1 down); unchanged at either end. */
export function moveLine<T>(lines: readonly T[], index: number, step: -1 | 1): T[] {
    const target = index + step;
    if (index < 0 || index >= lines.length || target < 0 || target >= lines.length) return [...lines];
    const moved = [...lines];
    [moved[index], moved[target]] = [moved[target], moved[index]];
    return moved;
}

const DECIMAL = /^\d+(\.\d+)?$/;

/**
 * Whether `quantity` is below `minimum`, both non-negative decimal strings, compared digit by digit
 * (no JS numbers). False when either is empty or not a number.
 */
export function isBelowMinimum(quantity: string, minimum: string | null): boolean {
    if (minimum === null || !DECIMAL.test(quantity.trim()) || !DECIMAL.test(minimum.trim())) return false;
    return compareDecimals(quantity.trim(), minimum.trim()) < 0;
}

function compareDecimals(a: string, b: string): number {
    const [aWhole, aFraction = ''] = a.split('.');
    const [bWhole, bFraction = ''] = b.split('.');
    const wholeA = aWhole.replace(/^0+(?=\d)/, '');
    const wholeB = bWhole.replace(/^0+(?=\d)/, '');
    if (wholeA.length !== wholeB.length) return wholeA.length - wholeB.length;
    const length = Math.max(aFraction.length, bFraction.length);
    const left = wholeA + aFraction.padEnd(length, '0');
    const right = wholeB + bFraction.padEnd(length, '0');
    return left < right ? -1 : left > right ? 1 : 0;
}
