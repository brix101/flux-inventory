import { describe, expect, it } from 'vite-plus/test';

import {
    afterNewVersion,
    lineColumnWidths,
    PRODUCT_MIN_REM,
    emptyRequisitionLine,
    requisitionEditing,
    requisitionLineDraft,
    requisitionLinesPayload,
    requisitionStatusSteps,
} from './requisition-lines';

const base = {
    id: 7,
    position: 0,
    product: { value: 3, label: '[HB-M8] Hex bolt M8' },
    quantity: '5.000',
    unitId: 9,
    unitCategoryId: 1,
    note: null,
    purchaseOrder: null,
};

describe('requisitionLineDraft', () => {
    it('keeps the supplier only when the server sent it', () => {
        expect('supplier' in requisitionLineDraft(base)).toBe(false);
        expect(requisitionLineDraft({ ...base, supplier: null }).supplier).toBeNull();
        expect(requisitionLineDraft({ ...base, supplier: { value: 4, label: 'Acme' } }).supplier).toEqual({
            value: 4,
            label: 'Acme',
        });
    });

    it('edits an empty note as text', () => {
        expect(requisitionLineDraft(base).note).toBe('');
    });
});

describe('requisitionLinesPayload', () => {
    it('sends the supplier only for someone who sees suppliers', () => {
        const line = requisitionLineDraft({ ...base, supplier: { value: 4, label: 'Acme' } });
        expect(requisitionLinesPayload([line], true)).toEqual([
            { id: 7, product_id: 3, quantity: '5.000', unit_id: 9, supplier_id: 4, note: '' },
        ]);
        const [hidden] = requisitionLinesPayload([line], false);
        expect('supplier_id' in hidden).toBe(false);
    });

    it('sends a cleared supplier as null and the note as typed (the server trims it)', () => {
        const line = { ...requisitionLineDraft({ ...base, supplier: null }), note: '  Rush  ' };
        expect(requisitionLinesPayload([line], true)[0]).toMatchObject({ supplier_id: null, note: '  Rush  ' });
    });

    it('sends a new line without an id or product yet', () => {
        expect(requisitionLinesPayload([emptyRequisitionLine(true)], true)[0]).toMatchObject({
            id: null,
            product_id: null,
            unit_id: null,
            supplier_id: null,
        });
    });
});

describe('emptyRequisitionLine', () => {
    it('gives each new line its own key', () => {
        expect(emptyRequisitionLine(false).key).not.toBe(emptyRequisitionLine(false).key);
        expect('supplier' in emptyRequisitionLine(false)).toBe(false);
    });
});

describe('requisitionStatusSteps', () => {
    it('runs Draft to Ordered, or ends at Cancelled', () => {
        expect(requisitionStatusSteps('approved').map((step) => step.label)).toEqual([
            'Draft',
            'To approve',
            'Approved',
            'Ordered',
        ]);
        expect(requisitionStatusSteps('cancelled').map((step) => step.value)).toEqual(['draft', 'cancelled']);
    });
});

describe('requisitionEditing', () => {
    const all = { create: true, edit: true, fulfill: true };

    it('edits a new one with create and a draft with edit', () => {
        expect(requisitionEditing(null, { ...all, create: false }, true).all).toBe(false);
        expect(requisitionEditing('draft', all, true)).toEqual({ all: true, suppliersOnly: false });
        expect(requisitionEditing('draft', { ...all, edit: false }, true).all).toBe(false);
    });

    it('lets a fulfiller who sees suppliers change only suppliers on an approved one', () => {
        expect(requisitionEditing('approved', all, true)).toEqual({ all: false, suppliersOnly: true });
        expect(requisitionEditing('approved', all, false).suppliersOnly).toBe(false);
        expect(requisitionEditing('approved', { ...all, fulfill: false }, true).suppliersOnly).toBe(false);
    });

    it('keeps waiting, ordered and cancelled ones read-only', () => {
        for (const state of ['to_approve', 'ordered', 'cancelled'] as const) {
            expect(requisitionEditing(state, all, true)).toEqual({ all: false, suppliersOnly: false });
        }
    });
});

describe('afterNewVersion', () => {
    const mine = { reason: 'typed', version: 'v1' };
    const server = { reason: 'saved elsewhere', version: 'v2' };

    it('keeps edits on screen but makes Discard land on the server’s newest data', () => {
        expect(afterNewVersion(true, mine, server)).toEqual({ data: mine, defaults: server });
    });

    it('shows the server’s data at once without edits', () => {
        expect(afterNewVersion(false, mine, server)).toEqual({ data: server, defaults: server });
    });
});

describe('lineColumnWidths', () => {
    it('leaves the product at least its minimum, with every column shown', () => {
        const widths = lineColumnWidths({ editable: true, showSuppliers: true, ordered: true });
        const fixed = [widths.quantity, widths.unit, widths.supplier, widths.note, widths.purchaseOrder, widths.actions]
            .map((width) => width ?? 0)
            .reduce((sum, width) => sum + width, 0);
        expect(widths.table - fixed).toBe(PRODUCT_MIN_REM);
    });

    it('drops the columns that aren’t shown', () => {
        const widths = lineColumnWidths({ editable: false, showSuppliers: false, ordered: false });
        expect([widths.supplier, widths.purchaseOrder, widths.actions]).toEqual([null, null, null]);
        expect(widths.table).toBe(widths.quantity + widths.unit + widths.note + PRODUCT_MIN_REM);
    });
});
