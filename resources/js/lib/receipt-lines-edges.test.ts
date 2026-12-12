import { describe, expect, it } from 'vite-plus/test';

import type { ReceiveLine } from '@/types/receiving';

import { hasQuantity, isAllFilled, isFull, isOverCap, receiptPayload, receiveAll, thousandths } from './receipt-lines';
import { isLeavingVisit, type VisitShape } from './unsaved-changes';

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

describe('thousandths, edges', () => {
    it.each([
        ['  1.5  ', 1500n],
        ['0001', 1000n],
        ['0.001', 1n],
        ['0.0', 0n],
        ['123456789012345678', 123456789012345678000n],
    ])('reads %j', (text, expected) => {
        expect(thousandths(text)).toBe(expected);
    });

    it.each(['+1', '1.0001', '1..2', '1 000', '١', '１', '0x10', 'Infinity', 'NaN', '1.2.3', '-0'])(
        'refuses %j',
        (text) => {
            expect(thousandths(text)).toBeNull();
        },
    );

    it('never rounds through a float', () => {
        // 0.1 + 0.2 style drift would show here.
        expect(thousandths('0.3')).toBe(300n);
        expect(thousandths('9007199254740993.001')).toBe(9007199254740993001n);
    });
});

describe('Receive all, edges', () => {
    it('fills a thousandths remaining exactly', () => {
        expect(receiveAll([line(1, { remaining: '0.001' })])).toEqual({ 1: '0.001' });
    });

    it('is already "all filled" when nothing remains anywhere', () => {
        const lines = [line(1, { remaining: '0.000', receivable: '0.000' })];
        expect(isAllFilled(lines, { 1: '' })).toBe(true);
    });

    it('treats a typed value equal by amount as filled, and garbage as not', () => {
        const lines = [line(1, { remaining: '2.500' })];
        expect(isAllFilled(lines, { 1: '2.5' })).toBe(true);
        expect(isAllFilled(lines, { 1: '02.50' })).toBe(true);
        expect(isAllFilled(lines, { 1: 'abc' })).toBe(false);
    });

    it('works with no lines', () => {
        expect(receiveAll([])).toEqual({});
        expect(isAllFilled([], {})).toBe(true);
        expect(receiptPayload([], {})).toEqual([]);
    });
});

describe('the cap, edges', () => {
    it('allows exactly the receivable and refuses one thousandth more', () => {
        const l = line(1, { receivable: '0.200' });
        expect(isOverCap(l, '0.2')).toBe(false);
        expect(isOverCap(l, '0.201')).toBe(true);
    });

    it('never flags an empty or unreadable quantity', () => {
        expect(isOverCap(line(1), '')).toBe(false);
        expect(isOverCap(line(1), 'abc')).toBe(false);
    });

    it('is full only at a zero receivable', () => {
        expect(isFull(line(1, { receivable: '0.000' }))).toBe(true);
        expect(isFull(line(1, { receivable: '0.001' }))).toBe(false);
    });

    it('counts only quantities above 0 (a garbage one is not a quantity)', () => {
        expect(hasQuantity('abc')).toBe(false);
        expect(hasQuantity(' 0.001 ')).toBe(true);
    });
});

describe('the payload, edges', () => {
    it('sends every line in page order, blanks as null, and keeps what was typed otherwise', () => {
        const lines = [line(3), line(1), line(2)];
        expect(receiptPayload(lines, { 1: ' 2 ', 2: '   ', 3: '0' })).toEqual([
            { id: 3, quantity: '0', received: '0.000' },
            { id: 1, quantity: '2', received: '0.000' },
            { id: 2, quantity: null, received: '0.000' },
        ]);
    });

    it('sends a line missing from the quantities as null', () => {
        expect(receiptPayload([line(9)], {})).toEqual([{ id: 9, quantity: null, received: '0.000' }]);
    });
});

describe('the unsaved-changes guard and the Receive post', () => {
    const post: VisitShape = {
        id: 'v',
        url: new URL('http://localhost/alpha/purchase-orders/1/receipts'),
        method: 'post',
        prefetch: false,
        async: false,
        only: [],
        except: [],
        reset: [],
        completed: false,
        cancelled: false,
        interrupted: false,
    };

    it('lets the Receive post (and the redirect to the receipt it brings) through', () => {
        expect(isLeavingVisit(post)).toBe(false);
    });

    it('still holds a link away from the Receive page', () => {
        expect(
            isLeavingVisit({ ...post, method: 'get', url: new URL('http://localhost/alpha/purchase-orders/1') }),
        ).toBe(true);
    });
});
