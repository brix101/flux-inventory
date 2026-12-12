import { describe, expect, it } from 'vite-plus/test';

import { checkTolerance, TOLERANCE_MESSAGE } from './receipt-tolerance';

describe('checkTolerance', () => {
    it.each([
        '0',
        '0.00',
        '2',
        '2.5',
        '2.50',
        '.5',
        '1.',
        '99.99',
        '100',
        '100.0',
        '100.00',
        '0100',
        ' 2 ',
        '+2',
        '+2.50',
        '+.5',
        '+100',
    ])('accepts %j', (text) => {
        expect(checkTolerance(text)).toBeNull();
    });

    it.each([
        '',
        ' ',
        '.',
        '100.01',
        '100.1',
        '101',
        '200',
        '1000',
        '0101',
        '1.234',
        '-1',
        '1e2',
        'abc',
        '+',
        '+.',
        '++2',
        '+-2',
        '+101',
        '+100.01',
    ])('refuses %j', (text) => {
        expect(checkTolerance(text)).toBe(TOLERANCE_MESSAGE);
    });
});
