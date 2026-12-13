import type { StatusStep } from '@/components/record/status-bar';
import type { PickedRecord } from '@/types/purchasing';
import type { RequisitionLineForm, RequisitionPageLine, RequisitionState } from '@/types/requisitions';

/** A requisition line as the lines table edits it. No prices: the PO lines made from it take them. */
export interface RequisitionLineDraft {
    /** React's key: stays with the line while lines move. */
    key: string;
    /** The saved line, or `null` for a new one. */
    id: number | null;
    product: PickedRecord | null;
    quantity: string;
    unitId: number | null;
    unitCategoryId: number | null;
    /** `undefined` when the viewer may not see suppliers (the server left it out). */
    supplier?: PickedRecord | null;
    note: string;
    /** The PO this line became, once ordered. */
    purchaseOrder: { id: number; number: string } | null;
}

/** The most lines a requisition may have (`Requisition::MAX_LINES`). */
export const MAX_REQUISITION_LINES = 200;

let keys = 0;

/** An empty line, waiting for its product. */
export function emptyRequisitionLine(withSupplier: boolean): RequisitionLineDraft {
    keys += 1;
    return {
        key: `new-${keys}`,
        id: null,
        product: null,
        quantity: '1.000',
        unitId: null,
        unitCategoryId: null,
        ...(withSupplier ? { supplier: null } : {}),
        note: '',
        purchaseOrder: null,
    };
}

/** A saved line as the table edits it. */
export function requisitionLineDraft(line: RequisitionPageLine): RequisitionLineDraft {
    return {
        key: `line-${line.id}`,
        id: line.id,
        product: line.product,
        quantity: line.quantity,
        unitId: line.unitId,
        unitCategoryId: line.unitCategoryId,
        ...('supplier' in line ? { supplier: line.supplier ?? null } : {}),
        note: line.note ?? '',
        purchaseOrder: line.purchaseOrder ?? null,
    };
}

/**
 * The lines as the form sends them. `supplier_id` goes only for someone who sees suppliers: absent,
 * the server keeps a saved line's supplier (and a new line has none).
 */
export function requisitionLinesPayload(
    lines: readonly RequisitionLineDraft[],
    withSupplier: boolean,
): RequisitionLineForm[] {
    return lines.map((line) => ({
        id: line.id,
        product_id: line.product?.value ?? null,
        quantity: line.quantity,
        unit_id: line.unitId,
        ...(withSupplier ? { supplier_id: line.supplier?.value ?? null } : {}),
        note: line.note,
    }));
}

/** The status bar's steps: the usual way through, or where a cancelled requisition ended. */
export function requisitionStatusSteps(state: RequisitionState): StatusStep[] {
    if (state === 'cancelled') {
        return [
            { value: 'draft', label: 'Draft' },
            { value: 'cancelled', label: 'Cancelled' },
        ];
    }
    return [
        { value: 'draft', label: 'Draft' },
        { value: 'to_approve', label: 'To approve' },
        { value: 'approved', label: 'Approved' },
        { value: 'ordered', label: 'Ordered' },
    ];
}

/** What a viewer may change on a requisition in `state`. */
export interface RequisitionEditing {
    /** Needed by, purpose and every line field. */
    all: boolean;
    /** Only each line's supplier (an approved requisition, with `requisitions:fulfill`). */
    suppliersOnly: boolean;
}

/**
 * A draft is edited with `requisitions:edit` (a new one with `:create`); on an approved one a
 * fulfiller who sees suppliers may change each line's supplier; nothing else changes.
 */
export function requisitionEditing(
    state: RequisitionState | null,
    can: { create: boolean; edit: boolean; fulfill: boolean },
    seesSuppliers: boolean,
): RequisitionEditing {
    if (state === null) return { all: can.create, suppliersOnly: false };
    if (state === 'draft') return { all: can.edit, suppliersOnly: false };
    return { all: false, suppliersOnly: state === 'approved' && can.fulfill && seesSuppliers };
}

/**
 * What the form holds once the server sends a newer version: the server's data becomes what
 * Discard returns to; edits in progress stay on screen (their Save is then refused as stale, and
 * says so), and without edits the screen shows the server's data at once.
 */
export function afterNewVersion<T>(dirty: boolean, current: T, server: T): { data: T; defaults: T } {
    return { data: dirty ? current : server, defaults: server };
}

/** The narrowest the Product column gets, in rem: "[P2600012] Hex bolt M8" stays readable. */
export const PRODUCT_MIN_REM = 16;

/** The lines table's fixed column widths in rem (`null`: the column isn't shown). */
export interface LineColumnWidths {
    quantity: number;
    unit: number;
    supplier: number | null;
    note: number;
    purchaseOrder: number | null;
    actions: number | null;
    /** The table's minimum width: every fixed column plus the Product minimum. Narrower, it scrolls sideways. */
    table: number;
}

/**
 * The lines table's column widths. Product takes what is left, never below
 * {@link PRODUCT_MIN_REM}: the table scrolls sideways instead (History beside the card at `lg`).
 */
export function lineColumnWidths(options: {
    editable: boolean;
    showSuppliers: boolean;
    ordered: boolean;
}): LineColumnWidths {
    const { editable, showSuppliers, ordered } = options;
    const widths = {
        quantity: editable ? 7 : 6,
        unit: editable ? 8 : 7,
        supplier: showSuppliers ? 12 : null,
        note: editable ? 10 : 12,
        purchaseOrder: ordered ? 7 : null,
        actions: editable ? 5 : null,
    };
    const fixed = Object.values(widths).reduce<number>((sum, width) => sum + (width ?? 0), 0);
    return { ...widths, table: fixed + PRODUCT_MIN_REM };
}
