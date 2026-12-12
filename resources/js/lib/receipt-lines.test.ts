import { describe, expect, it } from 'vite-plus/test';

import type { ReceiveLine } from '@/types/receiving';

import {
    emptyQuantities,
    hasQuantity,
    isAllFilled,
    isFull,
    isOverCap,
    receiptPayload,
    receiveAll,
    thousandths,
} from './receipt-lines';

function line(id: number, patch: Partial<ReceiveLine> = {}): ReceiveLine {
    return {
        id,
        product: `[P${id}] Product ${id}`,
        isService: false,
        ordered: '10.000',
        received: '0.000',
        remaining: '10.000',
        maximum: '10.200',
        receivable: '10.200',
        unitName: 'kg',
        ...patch,
    };
}

describe('thousandths', () => {
    it.each([
        ['0', 0n],
        ['1', 1000n],
        ['1.5', 1500n],
        ['1.', 1000n],
        ['.5', 500n],
        ['10.200', 10200n],
        ['99999999999.999', 99999999999999n],
    ])('reads %j', (text, expected) => {
        expect(thousandths(text)).toBe(expected);
    });

    it.each(['', '.', '-1', '1.2345', '1e3', 'abc', '1,000'])('refuses %j', (text) => {
        expect(thousandths(text)).toBeNull();
    });
});

describe('quantities', () => {
    it('starts every line empty', () => {
        expect(emptyQuantities([line(1), line(2)])).toEqual({ 1: '', 2: '' });
    });

    it('counts only quantities above 0', () => {
        expect(hasQuantity('')).toBe(false);
        expect(hasQuantity('0')).toBe(false);
        expect(hasQuantity('0.000')).toBe(false);
        expect(hasQuantity(undefined)).toBe(false);
        expect(hasQuantity('0.001')).toBe(true);
    });
});

describe('receiveAll', () => {
    it('fills each line’s remaining and leaves a line with nothing remaining empty', () => {
        const lines = [line(1), line(2, { received: '10.000', remaining: '0.000', receivable: '0.200' })];
        expect(receiveAll(lines)).toEqual({ 1: '10.000', 2: '' });
    });

    it('knows when every line already holds its remaining', () => {
        const lines = [line(1, { remaining: '6.000' }), line(2, { remaining: '0.000' })];
        expect(isAllFilled(lines, { 1: '6', 2: '' })).toBe(true);
        expect(isAllFilled(lines, { 1: '6.000', 2: '' })).toBe(true);
        expect(isAllFilled(lines, { 1: '5', 2: '' })).toBe(false);
        expect(isAllFilled(lines, { 1: '', 2: '' })).toBe(false);
    });
});

describe('receiptPayload', () => {
    it('sends every line in page order, an empty quantity as null', () => {
        expect(receiptPayload([line(3), line(1), line(2)], { 1: ' 2.5 ', 2: '', 3: '0' })).toEqual([
            { id: 3, quantity: '0', received: '0.000' },
            { id: 1, quantity: '2.5', received: '0.000' },
            { id: 2, quantity: null, received: '0.000' },
        ]);
    });

    it('sends what the page showed as received on each line, even a line left empty', () => {
        const lines = [line(1, { received: '4.000' }), line(2, { received: '0.500' })];
        expect(receiptPayload(lines, { 1: '6', 2: '' })).toEqual([
            { id: 1, quantity: '6', received: '4.000' },
            { id: 2, quantity: null, received: '0.500' },
        ]);
    });
});

describe('the cap hint', () => {
    it('flags only what goes past the receivable quantity, compared exactly', () => {
        const flour = line(1, { receivable: '2.001' });
        expect(isOverCap(flour, '')).toBe(false);
        expect(isOverCap(flour, '2')).toBe(false);
        expect(isOverCap(flour, '2.001')).toBe(false);
        expect(isOverCap(flour, '2.002')).toBe(true);
        expect(isOverCap(flour, '3')).toBe(true);
    });

    it('marks a line that can take nothing more', () => {
        expect(isFull(line(1, { receivable: '0.000' }))).toBe(true);
        expect(isFull(line(1, { receivable: '0.001' }))).toBe(false);
    });
});
