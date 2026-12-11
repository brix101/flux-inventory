import { describe, expect, it } from 'vite-plus/test';

import {
    draftOf,
    emptyLine,
    isBelowMinimum,
    linesPayload,
    moveLine,
    previewPayload,
    withSupplierChanged,
} from './purchase-lines';

const saved = draftOf({
    id: 7,
    position: 0,
    product: { value: 3, label: 'Hex bolt M8' },
    description: 'Hex bolt M8',
    supplierCode: 'AC-M8',
    quantity: '5.000',
    unitId: 9,
    unitCategoryId: 1,
    unitPrice: '250.0000',
    lineTotal: '1250.00',
    receivedQuantity: '0.000',
});

describe('linesPayload', () => {
    it('sends no totals, only what the server reads', () => {
        const [line] = linesPayload([saved]);
        expect(line).toEqual({
            id: 7,
            product_id: 3,
            quantity: '5.000',
            unit_id: 9,
            unit_price: '250.0000',
        });
        expect(Object.keys(line).some((key) => key.toLowerCase().includes('total'))).toBe(false);
    });

    it('sends a new line without an id or product yet', () => {
        const [line] = linesPayload([emptyLine()]);
        expect(line.id).toBeNull();
        expect(line.product_id).toBeNull();
    });
});

describe('previewPayload', () => {
    it('sends each line’s quantity and price in order, nothing summed', () => {
        expect(previewPayload([saved, { ...emptyLine(), quantity: '2', unitPrice: '' }])).toEqual({
            lines: [
                { quantity: '5.000', unit_price: '250.0000' },
                { quantity: '2', unit_price: '' },
            ],
        });
    });
});

describe('moveLine', () => {
    it('swaps with the neighbour and stays put at the ends', () => {
        expect(moveLine(['a', 'b', 'c'], 1, -1)).toEqual(['b', 'a', 'c']);
        expect(moveLine(['a', 'b', 'c'], 1, 1)).toEqual(['a', 'c', 'b']);
        expect(moveLine(['a', 'b'], 0, -1)).toEqual(['a', 'b']);
        expect(moveLine(['a', 'b'], 1, 1)).toEqual(['a', 'b']);
    });
});

describe('isBelowMinimum', () => {
    it('compares decimal strings exactly', () => {
        expect(isBelowMinimum('99.999', '100.000')).toBe(true);
        expect(isBelowMinimum('100', '100.000')).toBe(false);
        expect(isBelowMinimum('100.001', '100')).toBe(false);
        expect(isBelowMinimum('9', '10')).toBe(true);
        expect(isBelowMinimum('010', '9')).toBe(false);
        expect(isBelowMinimum('0.1', '0.25')).toBe(true);
    });

    it('is false without a minimum or a number', () => {
        expect(isBelowMinimum('5', null)).toBe(false);
        expect(isBelowMinimum('', '10')).toBe(false);
        expect(isBelowMinimum('abc', '10')).toBe(false);
    });
});

describe('withSupplierChanged', () => {
    it('drops the old supplier’s codes and minimums, keeping everything typed', () => {
        const saved = { ...emptyLine(), id: 7, supplierCode: 'AC-M8', unitPrice: '1.5000', quantity: '3.000' };
        const fresh = { ...emptyLine(), supplierCode: 'AC-NUT', minQuantity: '100.000', minQuantityUnitId: 2 };
        const plain = emptyLine();
        const [a, b, c] = withSupplierChanged([saved, fresh, plain]);
        expect(a).toEqual({ ...saved, supplierCode: null, minQuantity: null, minQuantityUnitId: null });
        expect(b).toEqual({ ...fresh, supplierCode: null, minQuantity: null, minQuantityUnitId: null });
        expect(c).toBe(plain);
    });
});
